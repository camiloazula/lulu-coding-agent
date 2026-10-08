# Backlog

What the finished roadmaps left behind, kept in one place so any of it can
be picked up later. A roadmap is a GitHub milestone, its tickets the plan;
this file stays. When an item is done, delete it here in the same PR. When a
milestone closes with something left behind, add it here.

Each item says where it came from, why it was left, where it lives, and how
to know it is fixed. `GUIDELINES.md` and the design docs (`docs/design/`)
remain the authority for how the code works today.

Last updated 2026-10-06, after the prompts roadmap (#165–#188 and its closing PR) and the providers epic (#172).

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
  process deleted or renamed away comes back (with its `base_url`) when the
  saving document still holds it, most likely in a long-running `lulu acp`.
  Additions are not recorded, so a deletion elsewhere cannot be told from a
  provider this process simply has; the real fix records additions too
  (`save_config_to_path` documents what is guaranteed; what remains is
  last-writer-wins settings and the residuals listed there: a write that times
  out in the client (2 s) may still land later against a newer file and refill
  the settlement slot, which a generation counter would guard). A
  provider whose address another process changed loses its mark when the older
  document is saved (entering the key again). A key can no longer reach an
  address it was not entered for: the keyring entry records it (#281). What
  is left of the two-step writes costs a key that is not used, never one sent
  elsewhere: quitting between a re-pointing's keyring write and its config save,
  or a re-pointing save that times out, leave the entry and the file at
  different addresses, and the next start refuses the key and says so.
  A reload no longer carries a held key to a provider whose address another
  process changed or that it deleted and re-created (#275). The TUI's own
  save no longer takes another process's write for its own: the watcher's
  baseline stays when the file had changed since it was last seen, and a key
  that wrote nothing leaves it alone. What is left: the watcher still does
  not run while a turn streams (the edit is seen after it), and the save
  that found the edit already wrote its settings over it.
- **The external-edit reload reads the keyring on the event loop's await:**
  `events/config_reload.rs` hydrates keys (`hydrate_pair`) in `spawn_blocking`
  and awaits it, the freeze and the quit-hang the off-loop key write avoids.
  While a key write waits for a Keychain prompt the watcher is suspended, and
  the finish writes the full in-memory global document, so an external edit made
  during a long prompt is overwritten (the same before, with a shorter window).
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
  but the name still resolves afterwards (the legacy names keep working with
  no section), and a provider a project's `.lulu/config.yaml` declares comes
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

  The draft (written 2026-09-18, before many later changes, so rewrite it
  from `git log` before using it):

  ```markdown
  ## 0.1.0 — 2026-09-18

  First public release.

  - One flat tool-using agent loop with a terminal UI, and every feature a
    pluggable capability: permission gating, workspace IO and shell, code
    maps and AST search, web search (DuckDuckGo, Exa, Tavily) and fetch
    behind an SSRF gate, browser control, thinking effort, context
    compaction, secret redaction, vision, session context, grounding, Agent
    Skills, MCP servers and deferred tool loading.
  - Providers are named by you (any number, over the `anthropic-compatible`
    and `openai-compatible` protocols, each with its own `base_url`), so
    local servers such as Ollama, llama.cpp and vLLM are a provider you add
    in `/provider`; a model is `<provider>:<model>`, and `anthropic` and
    `openai` still work with no `protocol`. Their API keys live in the OS
    keyring (macOS Keychain, Linux Secret Service, Windows Credential
    Manager), never in `config.yaml`: breaking for anyone who kept a key
    there (the line is ignored, with a notice at every start, and lulu never
    reads or moves it), and a
    machine with no keyring takes keys from `ANTHROPIC_API_KEY` /
    `OPENAI_API_KEY` for the providers named `anthropic` / `openai` only.
    `ctrl+r` shows a key while it is typed.
  - `--home <PATH>` / `LULU_HOME` move the config, sessions and logs, with
    their own keyring service, so an agent runs in a sandbox.
  - Breaking for SDK users: `AgentBuilder::provider` takes a provider's
    name and settings (`ProviderName`, `ProviderConfig`), `model::Provider`
    is now `BackendProtocol`, `ModelRef.provider` and the keys of
    `Config.providers` are `ProviderName`s, `ProviderConfig::api_key` is
    gone (give a key with `.provider_key`), and the builder never reads the OS keyring on its own
    (`.credentials(store)` fetches the keys of the providers the config
    marks).
  - Three modes of one binary: the TUI, `--one-shot`, and `acp` for editors
    that speak the Agent Client Protocol, with saved sessions reopened from
    the editor.
  - Telemetry is inert by default: nothing leaves the machine until an OTLP
    endpoint is configured, and payloads are exported only when
    `capture_payloads` is on.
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

## Left by the window plan (#200)

- The TUI gauge reads the engine profile from config (`ModelFacts::engine_of`:
  named, official cloud or detected), the agent from the detection cache
  (`Model::engine_profile`). Before detection runs a config-named engine gives
  the gauge a profile the agent does not have yet. No number differs today
  (D9); settle it when the plan first reads a fact (#205, #210).
- `capabilities/memory/src/recall.rs` still scales its spill count by the
  window (`SPILL_TOKENS_PER_ENTRY`, one entry per 8,192 tokens): a per-item
  count, not a share of the window, left outside the plan.

## Left by the other engines' thinking rows (#208)

- **The clouds' thinking is per model.** Anthropic, OpenAI and OpenRouter
  record thinking controls per model (Anthropic `GET /v1/models`
  `capabilities.thinking.types` and `capabilities.effort`; OpenRouter
  `data[].reasoning`; OpenAI's per-model `reasoning_effort` values), so the
  profile holds none. Read the capability the model list publishes and write
  `Off`/`Capped` only for a model that takes it. *From:* #208. *Where:*
  `sdk/providers/src/engine/profile.rs`, `thinking.rs`. *Done when:* a cloud
  model that lists the capability gets the field, one that does not gets
  today's request, with a test on a recorded model list of each.
- **Every documented thinking row waits for a live check.** llama.cpp,
  `mlx_lm` and `SGLang` are written from their specs and nothing was run;
  vLLM's and Ollama's `none`, LM Studio's Chat Completions control, and how
  these engines turn thinking off over Messages (Ollama's spec names `thinking`
  but not its values) are unstated. Epic
  #230 measures them and promotes (or corrects) each row. *From:* #208.
  *Where:* `sdk/providers/src/engine/profile.rs`. *Done when:* each row is
  *measured* or fixed, with the fixture recorded.

## Left by stopping a repeating reply (#207)

- **The rule sees only lines in one stream.** A loop on one unbroken line, or on
  lines under 60 characters, or inside a fenced block, or whose copies straddle
  a length-limit continuation (the watch is per stream), is not caught (the
  length limit still ends it), and the watch is off once a tool call has begun
  in the stream. A call written as text inside a fence or inline code is read
  as a mention, so the watch stays on in its body (the tool recovery reads such
  a call all the same): three back-to-back copies of a long line in it would
  cut it. *From:* #207. *Where:*
  `sdk/agent/src/runtime/repetition.rs`. *Done when:* a recorded reply that
  loops that way exists and a test stops it without a false positive on the
  repository's prose. The 2026-10-04 reply that motivated the ticket was not
  kept; keep the next one (`~/.lulu/sessions` holds only the last days).
- **The TUI's screen keeps the loop it showed.** The copies already drawn stay
  (the saved reply, `/copy`, one-shot's stdout and ACP's message end before the
  loop). *From:* #207. *Where:* `RepeatCut` in
  `clients/cli/src/events/agent_events.rs`. *Done when:* the TUI collapses the
  loop it showed into the notice, as it does a rejected draft.

## Left by the thinking cut-off (#206)

- **A draft split by a thought still shows its first piece as the answer.**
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
- **A rejection after a length-limit continuation hides text the run keeps.**
  The run joins the earlier reply to the retry's text (`continued_text`), but a
  rejection (a thinking cut, or the broken-stream re-send that came first)
  collapses everything the frontend holds since the last block, the earlier
  reply too, so the screen shows only the retry while the recorded answer has
  both. `FinishRejected`/`DraftRejected` carry no text, so the fix is a choice:
  scope the rejection to the stream's own text (say how much, or send it), or
  keep the earlier reply out of what a frontend may collapse. *From:* #206
  review. *Where:* `sdk/agent/src/runtime/finish.rs`, `iteration.rs`
  (`cut_thinking`) and the three frontends (`reject_draft` in the TUI, `Held`
  in `clients/acp/src/turn.rs`, `pending.clear()` in one-shot). *Done when:* a
  scripted continuation followed by a cut leaves the earlier reply standing in
  each frontend and in the recorded answer.
- **A cut on a Chat Completions stream leaves the request's input out of the
  turn's usage.** Only its thinking is counted (at the prose rate); that
  transport reports usage at the end, which a cut never reaches, while a
  Messages stream reports the input at `message_start` and is counted. Fold the
  corrected estimate of what was sent when no `UsageUpdate` reported the input.
  *From:* #206 review. *Where:* `sdk/agent/src/runtime/stream.rs`. *Done when:*
  a cut on a Chat Completions stream adds the estimated input to the turn's
  usage, and a Messages stream's reported input is not counted twice.

## Left by the thinking setting (#203)

- **No way to omit the effort hint on an engine with no recorded off switch.**
  Before, the pseudo level `off` sent no `reasoning_effort` /
  `output_config.effort` on any engine; D5 removed it and `thinking off` is
  refused where the profile records no off switch, so an endpoint that rejects
  the hint (a non-reasoning model, an older Claude, a strict local server) has
  no in-app remedy but the person's own `extra_body` cannot remove it either.
  Revisit when the engine checks of epic #230 fill the profiles (an engine
  with a measured toggle gets the switch) or if a report shows it hurting.

## Left by the thinking and effort controls (#214)

- **ACP does not announce the `thinking` option when a detected engine lands.**
  An engine that is not named in config is detected in the background, so its
  `thinking` option appears at the next option change or reply, not the moment
  detection finishes (the TUI picks it up on its next draw). Announce the
  options when the agent reports the engine (or `ModelMetadataReady`).
- **A provider with no effort levels still shows `effort: low` in the status
  line and welcome**, where `/status` shows no row; the D10 wording says
  nothing there. Pass no effort when `agent::effort_setting` is `None`.
