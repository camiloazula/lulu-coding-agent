# Backlog

What the finished roadmaps left behind, kept in one place so any of it can
be picked up later. A roadmap is a GitHub milestone, its tickets the plan;
this file stays. When an item is done, delete it here in the same PR. When a
milestone closes with something left behind, add it here.

Each item says where it came from, why it was left, where it lives, and how
to know it is fixed. `GUIDELINES.md` and the design docs (`docs/design/`)
remain the authority for how the code works today.

Last updated 2026-11-28, after Settings › Appearance (the last section); before it, 2026-11-10, after the prompts for local models; before it, the tool metadata for local models; before it, 2026-10-18, after the Lulu app (epic #449, closed by #464); before it, the review pane (#460); before it, 2026-10-11, after the bash timeout ticket (#397); before it, 2026-10-08, after the prompts roadmap (#165–#188 and its closing PR), the providers epic (#172) and its hardening (#249), and the context window per engine epic (#218).

## 1. Ready to build

Small, testable here with no network. They could make the next roadmap
on their own.

### Sessions

- **A saved session's `cwd` is the folder the process runs in** (`save_turn`,
  rewritten on every save), so `lulu acp`'s `session/list` folder filter and a
  load's path base follow the process, not the editor's folder. *From:* #305.
  *Done when:* a decision is recorded (the thread's folder, or the process's).
- **`lulu acp`'s tools work in the folder the server started in, not the
  editor's.** A thread's `!cmd` now runs in the folder the editor opened it in,
  but the bundle's io root is the process's, so a `bash pwd` of the model and
  the user's `!pwd` differ when the two folders do. *From:* the `!cmd` folder
  fix. *Done when:* the io root follows the thread's folder.
- **Search over what sessions said.** The session index (`index.sqlite`,
  [sessions.md](design/sessions.md), "The index") holds what a list row
  needs and no message text: a frontend's search reads the list
  (`list_sessions`) and nothing more. An FTS5 table beside `sessions`, filled from the
  same fold (the text of each message, kept by the line it came from so a
  `messages` record from `from` can drop what it replaces), would answer a
  search over every session without reading the logs. *From:* the SQLite
  index (2026-12-02), left out to keep the index small. *Done when:* a
  search over the store's sessions reads the index, a schema bump rebuilds
  it, and a replay without it answers the same.

### ACP

- **ACP sends no context gauge.** `ContextUsage` is not relayed, though ACP
  v1 has `usage_update` (tokens in the context and the window's size), stable
  in the pinned schema crate (1.9.1) ([acp.md](design/acp.md) §9.9). *From:*
  the ACP replay of recorded turns (2026-12-09). *Done when:* the router sends
  the active thread a `usage_update` from each `ContextUsage`, with a protocol
  test.
- **Whether Zed honours `messageId`.** lulu names every chunk's message
  ([acp.md](design/acp.md)); nobody has checked that Zed keeps an answer apart
  from the notice or the footer beside it by the id, or copies the answer
  alone. *From:* the same. *Done when:* checked by hand in Zed, and what it
  does is written in `acp.md`.

### Workspace file reads

- **A part of a file reads as its whole length on its row.** A `read` that
  returned the first 100 and last 50 lines of a 423-line file, or a line range
  of it, shows `423 lines` on its step row, the same as a whole read
  (`present::size` for `Kind::Read`, from `data.lines`, the file's total). The
  row should say what the model got (`150 of 423 lines`), as the task state
  does for the files it names (`excerpt_ranges`,
  [tool-metadata.md](design/tool-metadata.md)). *From:* a session whose turn
  read 150 lines of a 423-line file. *Where:* `sdk/agent/src/present.rs`.
  *Done when:* a partial read's row says how much it returned and of how many,
  in the TUI, the app and ACP, with a test in `present`.
- **A FIFO swapped in for a file blocks the read.** `workspace_fs`'s no-follow
  reads (`read_to_string_nofollow` and the walker's `.git` and `config` reads)
  check that a path is a regular file and then open it, so a FIFO put there in
  between blocks the open; the workspace context block's `read_regular`
  (`capabilities/workspace-context/src/context.rs`, `std::fs::metadata` and
  `File::open`) does the same on its own. *From:* the walker's linked-worktree
  rule, which reads `.git` files. *Done when:* `open_nofollow` opens read-only
  with `O_NONBLOCK` and checks the handle, which closes it for every caller of
  `workspace_fs`, and `read_regular` goes through that helper instead.
- **A parse error in an ancestor's ignore file aborts a hash of the tree.**
  Below a repository's top the `ignore` crate still parses every ancestor's
  ignore files up to `/`, and a bad glob in one comes back as the walk's first
  `Err`, which `hash_tree` (`sdk/capabilities-core/src/spill/freshness.rs`)
  turns into a failed hash. *From:* the walk's ignore boundary. *Done when:* a
  walk error from an ignore file above the root is skipped, not returned.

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
  here) only where the engine has an off switch and no effort level of the
  model goes on the wire (a person's `reasoning_budget` is held on any engine). *Done when:* a bench of
  `rename` on the 9B (`MODEL=openai:Ornith-1.5-9B-MLX-4bit`,
  `PROMPTBENCH_TASKS=rename`, at least 4 runs a side) at a lower effort, or
  with a `reasoning_budget`, finishes in under the bench's limit more often
  than the default does, recorded in the engines doc; otherwise the item is
  dropped.
- **Tool definitions from MCP servers and plugins go to the model
  unredacted.** Redaction runs over a request's messages where it is
  serialized (`sdk/agent/src/runtime/request_cycle.rs`, the
  `redaction::scrub_messages_for_session` pass), never over its tools, so a
  secret in a server's or a plugin's tool description or schema is sent as
  it is (and the trace shows it as sent: `agent::sent`; the session's record
  on disk is scrubbed). *From:* the trace's
  record of what each request was sent (PR 2 of the trace roadmap).
  *Done when:* the tools part of a request goes through the same redaction
  as its messages, with a test that plants a secret in a tool's description
  and schema.

### Terminal progress

- **The app's rows read what the conversation is doing from `Activity`.**
  `Workspace::state()` (`clients/app/src/views/mod.rs`) classifies it again
  from its own fields, and reads "stopped" by scanning `turns()` at
  `TurnIdle`; only the running line over the content reads
  `Conversation::activity` today. Moving the rows onto `agent::turn::Activity`
  can change when a failed turn's row reads "stopped early", so it is a change
  of its own, checked on that row and the app's screenshot references.
  *From:* the terminal progress bar. *Done when:* the app's state is read from
  `Activity` and the failed-turn row is unchanged, or a different wording is
  decided.
- **A one-shot turn can show the bar on stderr.** `lulu -1` keeps stdout for
  the answer, so a bar on stderr would not break a script, but no bar is
  drawn there today. *From:* the terminal progress bar. *Done when:* decided;
  if wanted, a test shows stdout stays the answer alone and the bar goes to
  stderr only in a terminal on the allow-list.
- **The running line does not hear the system's Reduce motion.** The line
  holds its band still when GPUI says less motion is asked for
  (`App::reduce_motion`), but gpui-pre 0.3.9's macOS platform never sets that
  from the system's Accessibility setting, so on a Mac the band always moves
  while a turn runs in front. Reading the setting needs the AppKit call
  (`NSWorkspace.accessibilityDisplayShouldReduceMotion`), which the app has no
  binding for without a new dependency. *Where:* `moves` in
  `clients/app/src/views/run_line.rs`. *Done when:* GPUI sets it from the
  system (re-check at each gpui-pre bump), or the app reads it and calls
  `set_reduce_motion` at start and on change, with Reduce motion on giving the
  still line in `just run-app`.
- **The running line's band, seen at the display's rate.** The boards hold the
  clock still, so they show the still line; the band's pass has been measured
  headless, not watched. *Done when:* in `just run-app`, a turn's band crosses
  smoothly on a 60 Hz and a 120 Hz display, stops (the still line) when the
  window goes behind another, and the red goes out 5 s after a failure.
- **A frame of the running line draws the whole shell.** The line hangs in
  the shell, so each of its frames while a turn runs draws the shell again,
  the sidebar with it; the session comes from its cache. Hanging the line
  beside a cached shell does not help: a cached view drawn again draws every
  cached view inside it, so the session would be drawn for each step of a
  sidebar light ([app.md](design/app.md) §5). Making the sidebar a cached
  view of its own inside the shell would let a frame of the line reuse it, so
  the shell's cost per frame while a turn runs would fall to the line's own. *Where:* `clients/app/src/views/shell.rs`,
  `clients/app/src/views/sidebar.rs`. *Done when:* a frame of the line draws
  neither the sidebar nor the session, measured by the line's cost test
  (`only_the_line_asks_for_frames`), and the sidebar's light still does not
  draw the session.

### Trace view

- **A turn's trace record is never trimmed.** What `Transcript::trace` reads
  (each turn's requests, calls, waits, parts and asides, `TraceLog` in
  `sdk/agent/src/turn/trace/record.rs`, kept in the turn's `Mark`) grows with
  the conversation; `set_taken_cap` bounds the blocks, not it. It is small per
  turn (a first line of text, no payloads), but a long session keeps all of
  it. *From:* the trace in the reducer (Trace view PR 1). *Done when:* the
  record of a turn whose blocks were all dropped past the cap is dropped too,
  with a test that a capped transcript's record stays bounded.
- **A time of day in the trace is read at today's offset.** `Clock::offset()`
  (`clients/app/src/clock.rs`) gives the offset from universal time now, and
  the trace's facts (`Started`, `Sent`) read every turn at it, so a turn from
  before a change of clocks (summer time) says its time an hour off. *From:*
  reading a node (Trace view PR 4). *Done when:* the facts read each moment at
  the offset in force then (the SDK takes a way to find it, not one offset),
  with a test across a change of clocks.
- **Some model calls of a session have no node in the trace.** The
  session's title (`agent::title`), the exact token count asked of an engine
  near the window's end (`runtime/exact_count.rs`) and an image's
  description (`describe_image`, the vision capability's) each call the model
  and draw nothing: their time and tokens are not in any turn's trace, as a
  compaction's summary call now is (`Compacted`'s `summary`). *From:* the
  nodes the trace skipped (trace PR 3 of 4). *Done when:* each says its model
  call (its model, its time, its tokens) and the trace draws it where it
  happened (an aside of the turn's row, or after the turn it followed), with
  a test feeding each.
- **Your own runs are not in a saved turn's record.** Your own `!cmd`, and a
  revert or a commit from the Changes pane (the window's own runs,
  `Transcript::window_run`), reach only the app's reducer, never the session
  layer that writes the record, so a turn read back from it has no node for
  them ([sessions.md](design/sessions.md), "What a turn did is kept beside
  the transcript"). *From:* the trace record on disk. *Where:*
  `sdk/agent/src/shell.rs` and the session layer (`sdk/agent/src/session/`).
  *Done when:* a `!cmd`, and a revert or a commit from the Changes pane, are
  recorded like a turn's calls, with a test that reads each back.
- **A turn's work row does not open the Trace view.** A click on a folded
  work row in the conversation (`3 steps · 8.1s`) opens the row in place and
  nothing more; there is no way from it to the turn's frame on the plane.
  *From:* the Trace view's first design, which named it and did not build it.
  *Where:* `clients/app/src/views/transcript/`, `clients/app/src/views/trace/`.
  *Done when:* a way from the work row (a control on it, or a key) switches
  the session to Trace with that turn's frame in view, with a screenshot test
  for the control.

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
| llama.cpp server | `llamacpp.md` | 0 (measured in #221; a model-load out-of-memory, router mode and context shift on were not run) |
| mlx_lm.server | `mlx-lm.md` | 5 (measured in #226; out-of-memory, `max_tokens: 0`, rotating caches, a second template, one cache miss) |
| vLLM | `vllm.md` | 4 (measured in #223) |
| SGLang | `sglang.md` | 6 |
| Anthropic cloud | `anthropic.md` | 4 |
| OpenAI cloud | `openai.md` | 5 |
| OpenRouter | `openrouter.md` | 11 |
| Others (DMR, Lemonade, vllm-mlx, TabbyAPI, llamafile) | `others.md` | 9 |

### Terminal progress

Not done: the hand check of the progress bar in Ghostty and in iTerm2 3.6.6
or later. Each: a turn longer than 20 s keeps its bar; an approval shows it
paused and a failure red for about 5 s; idle, quit, `kill -TERM` and a forced
panic each clear it. In Terminal.app, tmux before 3.7, `lulu -1 "hi" | cat`
and `lulu acp` nothing is drawn. *From:* the terminal progress bar. *Done
when:* run, and what each terminal drew is recorded in `docs/design/tui.md`
section 4.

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
- **Terminal progress, opt-out:** a setting `ui.terminal_progress: off` that
  turns the progress bar off in every terminal, read at start-up like the rest
  of `ui.*`. Not built yet: a terminal the allow-list gets wrong is fixed in
  the list first. Add it to the config schema (`sdk/config/src/schema/ui.rs`),
  to `docs/design/tui.md` section 4 and to the README's colours paragraph.
- **CHANGELOG:** add `CHANGELOG.md` with the first entry, drafted below, dated on
  the release day.

  The draft (written 2026-10-08, after the providers hardening; rewrite it
  from `git log` before using it):

  ```markdown
  ## 0.1.0 — <release day>

  First public release.

  - One flat tool-using agent loop with a terminal UI, and every feature a
    pluggable capability: permission gating, workspace IO and shell, code
    maps and AST search, fetch behind an SSRF gate, plugins (browsing and
    web search are first-party plugins), thinking and reasoning effort,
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
  - A Security page (the terminal's Security tab, the app's Security section,
    `/security` in an editor; a bare `/sandbox` opens it): the sandbox's
    switches, the permission mode, what each guard reads and does in the
    mode, the protected places and where provider keys are kept. There you
    can also choose where keys are kept: `key_store: keyring` (the default) or
    `env`, which never touches the OS keyring and reads every key from
    `api_key_env`. It is saved to your own config (a project's is ignored),
    applies at the next start, and `LULU_KEYRING` wins for a run; in an editor
    it is `/security keys keyring|env`. A config file that cannot be read keeps
    keys on the environment, with a notice. Under `env` the keys of MCP servers
    and plugins are read from lulu's own environment when the server starts:
    a server you configured from the variable of the same name as the secret or
    the one a `secret_env` map in your own config names, a plugin's from the
    variable you allow for it (`Use $BRAVE_API_KEY` on its key, which writes the
    entry to `secret_env`) and none before; the app, the terminal and an editor
    show where each comes from and whether it is set, with nothing to type.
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

- **Every documented thinking row waits for a live check.** `SGLang` is
  written from its spec and was run on one model (#224; `mlx_lm` was measured in #226, llama.cpp in #221);
  Ollama's `none` turned thinking off on one model (`ornith-1.5:35b`, #220), but
  its row waits for a second model before it is recorded; LM Studio's Chat
  Completions control, and how these engines turn thinking off over Messages
  (Ollama's spec names `thinking` but not its values) are unstated. Epic
  #230 measures them and promotes (or corrects) each row. *From:* #208.
  *Where:* `sdk/providers/src/engine/profile.rs`. *Done when:* each row is
  *measured* or fixed, with the fixture recorded.

## Left by the llama.cpp live check (#221)

- **A small reasoning budget on gpt-oss can fail the reply, streamed.** A
  `thinking_budget_tokens` of 64 answered HTTP 500 ("The model produced output
  that does not match the expected peg-native format") in 4 of 16 non-streamed
  requests; 256 and 0 never did in 20 each. The adapter writes no cap under 256
  (`LLAMA_CPP_MIN_BUDGET`), which covers the plan's small allowance near the
  window's end. Not measured: whether a streamed request fails the same way, or
  after a 200 with an error event. *From:* #221. *Where:*
  `providers::engine::thinking::llama_cpp`, `error-thinking-budget-64.json`.
  *Done when:* a streamed probe at 64 is recorded, and the floor kept or moved.
- **llamafile's default port is not llama.cpp's.** The preset for a new
  llama.cpp provider is now `localhost:9931` (b11960's default); llamafile's
  combined mode still listens on 8080, so a llamafile provider needs its
  `base_url` set. *From:* #221. *Where:* `providers::engine::preset_base_url`.
  *Done when:* llamafile is told apart, or the guide says to set the address.
- **Not run.** A model-load out-of-memory (the server exits; not provoked on a
  shared machine), router mode (started without `-m`), and `--context-shift`.
  *From:* #221. *Where:* `engines/llamacpp.md` "Not measured".

## Left by stopping a repeating reply (#207)

- **The thinking is watched too, since 2026-11-06.** The watch reads the
  thinking deltas with a second instance (`engines.md`, "A thought that
  repeats itself is stopped before its limit"), armed with the thinking limit
  and recovered as a thinking cut-off. The blind spot below holds for it as
  for the text: a loop with differing lines between the copies is not read.
  The watch reads the thinking on every engine and every request, with or
  without a limit; where the re-ask would be the same request (no off switch,
  or reasoning already off) the model is told instead, and a second stop in a
  row ends the turn (`engines.md`, "The client-side thinking cut-off").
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
  and a blank, a hundred times as a line of fewer than five words (a
  thousand in a fence), or three times as a block of prose (fifty times in a
  fenced block, or as a block of short lines with a fence in it), is cut like
  a loop. A unit of fewer than five words on one unended line (`eval, eval,
  …` with no newline) is not read.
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

*From:* #397 (tool metadata, ticket 6). The timeout message gave the background
advice with `&` and a file that `read` reads, because `bash` had no job tool and
no streaming output.

- **Background jobs as a `bash` feature.** Done by #877: a command still
  running after its foreground budget, or started with `background: true`,
  carries on as the session's one job; `wait` and `stop` are tools; the
  `timeout` argument and the advice with `&` are gone, and a command killed at
  the hard limit keeps its partial output
  ([tool-metadata.md](design/tool-metadata.md#jobs-a-bash-command-that-outlives-its-call)).
  What is left of it: more than one job at a time (a plain second command
  stays in the foreground, and a second `background` is refused at once,
  naming the running one), and a job that ended while no turn ran (the
  next turn is no longer told: the news of a job reaches the model only in
  the run that owns it (the run that started it or took an interest in it, or
  one of the turn it resumes), and any other run records it as
  `NudgeKind::JobEndedEarlier` and says nothing, `wait` still giving the
  result; a notice a person sees between turns, in the transcript, stays a
  follow-up, since a frontend shows nothing between turns). Stopping a turn
  now ends the job it started.
- **An idle-output timeout.** A command that prints nothing for a long time is
  not told from one that is slow: it is a job after the foreground budget
  either way, and the model polls it with `wait`. *Where:* the same wait in
  `Inner::bash_with`. *Done when:* a job silent for a set time says so in the
  result of `wait`.

## Left by the SGLang live check (#224)

- **SGLang's cached tokens are not measured.** The launch config has the radix cache
  off (it crashes on this hybrid model under MLX), so `cached_tokens` is never set.
  *Where:* a run with the cache on, or a CUDA build. *Done when:* `cached_tokens` and
  a whole-prompt count are recorded from a repeated request.

## Left by the Splash adapter

Splash 1.8.0 was named from its source and docs ([engines/splash.md](design/engines/splash.md)); it runs on Apple silicon only. A live check on 2026-12-09 (an Apple M5 Pro) recorded its `Server: Splash` header and its real `/v1/models` item, counts on both protocols, the window read from the engine and an over-window refusal; nothing in its thinking rows is measured. A live run (`lulu engine check`, `--efforts`) settles each of these and replaces the remaining `source` fixtures in `sdk/providers/tests/fixtures/engines/splash/` with `live` ones.

- **An alias's `/v1/models` item.** The live server listed one model and no alias, so the fixture's alias item is from source. *Done when:* a live list with an alias is recorded, and `max_model_len` is read against the `--max-context` it was started with.
- **Counts against `usage`.** Neither count endpoint was compared with a reply's `usage.prompt_tokens`. *Done when:* both are, with and without tools and thinking, on one template.
- **Both cost facts.** `cached_tokens` and whether the prompt count includes the cached prefix; the profile's `cost` is unknown. *Done when:* they are recorded from a repeated request on both protocols.
- **The thinking rows.** `off`, `cap`, `effort` and `toggle` are documented from the API doc, on both protocols, and run on none. *Done when:* each is checked on two chat templates and promoted to measured.
- **The adaptive row.** Over Messages a request that thinks with no cap to write is `thinking: {type: adaptive}` (`thinking.rs`, `splash`), from the source's `_thinking` and not run. *Done when:* it is run on two chat templates and shown to reason at `output_config.effort`, bounded by `max_tokens`.
- **`reasoning.thinks` is not read.** `data[].reasoning.thinks` says whether the model thinks, but lulu does not read it, so a model that does not think still gets the thinking fields, and Flint and Inkling 2 (below), which have no off switch, are offered "thinking off". *Done when:* the list's `thinks` is read per model, a non-thinking model is sent no thinking fields, and a model with no off switch is not offered one.
- **`remember_list` keeps old effort levels when the list becomes unreadable.** `remember_list` (`effort_levels.rs`) returns without touching what it holds when a list has no readable `data` array, and keeps a model's earlier levels when its entry no longer publishes any, so levels the server has since dropped can still be offered. *Done when:* a list that cannot be read, or an entry with no levels, clears that model's levels, or keeping them is recorded with its reason.
- **Flint and Inkling 2.** Neither has an off switch (the doc says Flint decides each turn and Inkling 2 reasons briefly at `none`). *Done when:* `reasoning_effort: "none"` and `thinking: disabled` are run on each and the profile says what holds.
- **The window's edge.** The source refuses a prompt of exactly the window (`>=`) and clamps a reply to what the prompt leaves (`server/frontend.py` 423-426, 1180-1190); neither is run. *Done when:* both are run.
- **Auth.** A bearer key and `x-api-key` on `/v1/models` and the count endpoints. *Done when:* both are recorded.

## Left by the review pane (#460, PR #474)

- **The commit message has no draft.** The dialog's message is a plain field; a
  draft from the aside agent (a second tool-less agent on the stateless path,
  from the turn's words and the diff) would cost a model call each time it opens.
  *Where:* `views/pane/commit.rs`. *Done when:* a draft fills the field once the
  dialog is open, can be edited or ignored, and is never sent without being
  seen.

## Left by sessions and workspaces (#458, PR #477)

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

## Left by the answer's Markdown (#515)

- **Part of the answer's Markdown scale is not the component wrapper's to set.**
  gpui-component 0.7.3's `TextViewStyle` styles the paragraph gap, a heading's
  *size*, the code block, the table, its header and its cells, and inline
  code's colour and background. The rest is fixed in the renderer, `gpui-base`
  (all in [longbridge/gpui-kit](https://github.com/longbridge/gpui-kit) at tag
  `v0.7.3`; no issue is filed upstream, so the lines are the link). The app
  takes what the library draws and has no second renderer:
  - inline code is in the theme's mono face (Geist Mono) but at 0.875 of the
    body, 12.25 px where the design says 13
    ([`node.rs:2422`](https://github.com/longbridge/gpui-kit/blob/v0.7.3/crates/base/src/text/node.rs#L2422));
  - a link, a file path included, is underlined at 0.4 of its colour, and no
    style turns that off
    ([`node.rs:2841`](https://github.com/longbridge/gpui-kit/blob/v0.7.3/crates/base/src/text/node.rs#L2841));
  - a list marker is `muted`, where the design asks for `hint`: markers, quotes
    and done tasks share `muted_foreground`
    ([`node.rs:3305`](https://github.com/longbridge/gpui-kit/blob/v0.7.3/crates/base/src/text/node.rs#L3305));
  - an item's gap is 0.25 of the body (3.5 px, the design says 4) and a nested
    list's indent 1.4 of it (19.6 px, "one gutter")
    ([`node.rs:3383`](https://github.com/longbridge/gpui-kit/blob/v0.7.3/crates/base/src/text/node.rs#L3383));
  - a heading's gaps are 1.1 to 1.6 of its size above and 0.35 below (about a
    line above, as the design says, but not settable;
    [`node.rs:2867`](https://github.com/longbridge/gpui-kit/blob/v0.7.3/crates/base/src/text/node.rs#L2867)),
    and an h6 is `muted`
    ([`node.rs:3904`](https://github.com/longbridge/gpui-kit/blob/v0.7.3/crates/base/src/text/node.rs#L3904)).

  The heading gaps and the h6 colour are dropped by the component wrapper, not
  by the renderer: `gpui_kit::base::TextViewStyle::with_heading` takes a whole
  `StyleRefinement`, applied after the heading's own padding, but the
  wrapper's `resolve_component_style` passes only a `text_size` into it
  ([`compat.rs:348`](https://github.com/longbridge/gpui-kit/blob/v0.7.3/crates/component/src/text/compat.rs#L348)).
  The app stays on the wrapper because the headings' defaults already read as
  the design asks (about a line above, a little under) and the wrapper is what
  installs the shared code-block highlighter the fenced code uses
  (`compat.rs`, `request_layout`); the base `TextView` is the route if the
  gaps ever need setting. *From:* #515. *Where:* `clients/app/src/theme.rs`
  (`text_view_style`), `docs/design/app.md` §15 (The Markdown scale). *Done
  when:* an upstream issue exists for the component wrapper (the heading
  refinement, a marker colour apart from `muted_foreground`, inline code's size
  scale, and a way to draw a link without its underline) and a release closes
  it (re-check with `cargo update -p gpui-kit`).

## Left by the Lulu app (epic #449)

What the app's tickets left that is not in the two lists above (the review
pane's and the sessions'). The app is macOS first; its screenshots, its dock
badge and its notifications are written against the Metal path.

- **Linux and Windows builds.** GPUI's Metal path is the mature one and the
  design assumed macOS; the app is built, run and gated only there. Done from
  a Mac (#496, part one): `deny.toml` and `about.toml` audit
  `x86_64-pc-windows-msvc` as well (dwrote, MPL-2.0, appears; `just deny` is
  green), the notices cover the Windows crates, and the opener, the sound and
  the badge have a platform each behind `clients/app/src/platform.rs`, read for
  all three platforms by unit tests (`app.md` §13, "Platforms"). A build for
  the two targets was tried from the Mac and stops before the app's own code:
  the C build scripts (`aws-lc-sys`, `freetype-sys`, the tree-sitter grammars)
  need a cross C toolchain, and on Windows `gpui-pre`'s `build.rs` needs
  `llvm-rc`. The OS sandbox's Windows path alone is built and tested here
  (`just no-sandbox`, `--cfg lulu_no_sandbox`; epic #704); on a Linux machine
  the Landlock path still has to be run (`capabilities/io/tests/sandbox.rs`),
  and on Windows, once nono has a backend, #712. *From:* epic #449, #451 (PR #468), #458 (PR #477). *Where:*
  `clients/app`, `deny.toml`'s `[graph]`, `THIRD-PARTY-NOTICES-lulu-app.md`
  (the union of the four audited platforms). *Left, on the machines:*
  - **Linux:** `just clippy-app` and `just test-app` on
    `x86_64-unknown-linux-gnu` (GPUI's Vulkan path; the system packages gpui
    needs are not recorded yet), then `just verify`; a Linux set of screenshot
    references or the boards compared with a stated tolerance (they are
    macOS-only today, `tests/screenshots.rs`); what `xdg-open`, the sound
    (`canberra-gtk-play`, `paplay`) and a named editor do on a real desktop; a
    first-run answer for the Settings row named `macOS`, which reads `Notifications
    need the Lulu app` off macOS and means the bundle.
  - **Windows:** the build itself (MSVC, `llvm-rc`), then `just clippy-app` and
    `just test-app`; `windows_subsystem = "windows"` in `main.rs` so that no
    console opens (and `CREATE_NO_WINDOW` on the programs the app starts, once
    it is set); `explorer.exe`, PowerShell's `SystemSounds` and Notepad on a
    real machine; that an editor named `code` is found (Rust starts `code.cmd`
    only by its extension; the editor box now asks for an `.exe`'s full path);
    explorer's own argument parsing (commas, switches): an address has its
    commas percent-encoded, but a comma in a folder path such as
    `C:\Users\Doe, John\` breaks `show_folder` the same way, so check it on a
    real box; the editors get paths without the verbatim `\\?\` prefix that
    `std::fs::canonicalize` gives (`Platform::shown` strips it): check it
    on a real box; the tests that run `sh` (`review.rs`) and the SDK's shell
    backend under Windows.
  - **Both:** whether gpui's system notifications arrive with Allow once and
    Deny; a taskbar overlay or launcher count if the missing badge is missed.
  *Done when:* `just verify` passes on Linux (the boards compared, or a Linux
  set of references) and on Windows.
- **Re-check the zbus advisories on 2026-12-20.** `deny.toml` ignores
  RUSTSEC-2026-0370 (`zvariant`), -0371 (`zbus_names`) and -0372
  (`zvariant_derive`): unmaintained, merged into zbus 6, reached through
  `secret-service` and `zbus-secret-service-keyring-store` (on zbus 5) from
  `credential-store` on Linux. Renewed once, on 2026-11-22 (#497):
  `secret-service` had only a pre-release on zbus 6 (6.0.0-rc.1) and the
  keyring store had not moved. *From:* #478 (PR #479), #497. *Done when:* the
  keyring store releases on a stable `secret-service` 6 (bump both, drop the
  three ignores), or the date has come and the ignores are renewed with a
  reason.
- **Move off chrono.** RUSTSEC-2026-0543 names `chrono` unmaintained, every
  version, with `jiff` and `time` as the alternatives; `deny.toml` ignores it
  since 2026-11-22 so the gate can pass. Seven crates name it (`agent`,
  `telemetry`, `capability-memory`, `capability-sessions`,
  `capability-workspace-context`, `lulu`, `lulu-app`), in about 77 places:
  the time now, the timestamps written into sessions and logs, and the app's
  day arithmetic. The move has to write and read those timestamps as they are
  on disk today. *From:* #497's PR. *Done when:* no lulu crate
  depends on `chrono` and the ignore is gone (a dependency may still bring it
  in; then the ignore's reason says which).
- **The boards' stand-in agent keeps sessions from one run to the next.**
  `sessions::stand_in` makes `/tmp/lulu-boards/stand-in` with
  `create_dir_all` and its memory file backend keeps the sessions it saves in
  `stand-in/sessions`, so each run's stand-in sees the earlier runs' sessions;
  no board draws it today. *From:* #509 (PR #514). *Where:*
  `clients/app/tests/screenshots/sessions.rs`. *Done when:* `stand-in/` is
  emptied once per run, after the lock in `run()` (not in `stand_in()`, which
  a flow calls twice for one folder).
- **The commit message has no draft** and **a command's output does not
  stream** are under the review pane (#460) above; **system notifications in
  an app bundle** is under the sessions (#458).
- **ast-grep is held at 0.45.2 by gpui-component's tree-sitter.** gpui-kit
  0.7.3 (pinned `=0.7.3` with gpui-pre `=0.3.9` and gpui-component-macros
  `=0.7.3`, #495) compiles and runs with lulu, but gpui-component 0.7.3 asks for
  `tree-sitter ^0.26.13`, while ast-grep-core and -language 0.45.3 and every
  later release (0.50, 0.51) ask for `^0.27.0`; cargo refuses the pair because both link the native
  `tree-sitter` library (`package tree-sitter links to the native library tree-sitter, but it
  conflicts with a previous package which links to tree-sitter as well`), so
  `capability-io` is pinned `=0.45.2`. *From:* #451 (PR #468), #454
  (PR #471), #495. *Where:* the workspace manifest's comments and
  `capabilities/io/Cargo.toml`. *Done when:* a gpui-component release asks for
  tree-sitter `^0.27` (re-check with `cargo update -p gpui-kit`, last
  checked 2026-10-18 against gpui-kit 0.7.3 and tree-sitter 0.27.1), and
  `capability-io` moves to ast-grep 0.51 or later (the pin is dropped).
- **Inline code in a wrapped paragraph was not reproduced headless.** #451 saw
  gpui-base 0.6.1 draw the word before an inline code span on a line of its own
  in the real window; the headless boards drew the same paragraph correctly on
  0.6.1, so the Done board's paragraph is a reference, not proof, that
  longbridge/gpui-kit#3046 fixed it. *From:* #451 (PR #468), #495. *Where:*
  `clients/app/tests/screenshots/boards.rs` (`answer_beats`). *Done when:* a
  person has opened `just run-app` on a local provider and read a long answer
  with code spans at a wrap point on 0.7.3.
- **Not tested: the system appearance observer, and a typed message in a real
  window.** gpui has no way to raise the appearance event in a headless window
  (`follow_system` and `choose` are tested directly), the live-turn still is
  dark only because it chooses the Lulu home once per process, and the first
  turn typed by a person into the opened window was not done: the turn ran
  headless through the same window code against oMLX. *From:* #463 (PR #481),
  #451 (PR #468). *Done when:* a person has opened `just run-app` on a local
  provider, typed a turn, dropped a file, answered a question from the other
  session's notification and seen the badge.


## Left by the MCP server names

- **`mcp_call_tool`'s session allow spans servers.** A session rule is the
  tool's name, bound to an owner only for the `mcp__` wrappers
  (`ToolDef::owner`), so an allow for the session of `mcp_call_tool` covers
  any server and tool it is later asked to call. *From:* the MCP server names
  ([approvals.md](design/approvals.md)). *Done when:* the rule for
  `mcp_call_tool` is bound to the `server` and `tool` of the call it was kept
  for, or the question offers no allow for the session.
- **A plugin's hook does not see through `mcp_call_tool`.** A matcher such as
  `mcp__jira__.*` is matched against the name of the call, `mcp_call_tool`, so
  a call to a plugin's tool through it is not asked about: no hook
  reads its `server` and `tool` arguments. *From:* the MCP server
  names. *Done when:* a hook's matcher also reads the `mcp__` name of the tool
  an `mcp_call_tool` names, or the doc says plainly that it cannot.
- **A deferred `Decision::Approve` can run on another server.**
  `PermissionCapability` honours the approval of a resumed call
  (`capabilities/permission/src/lib.rs`, `Some(Decision::Approve)`) by name
  alone, so when a config change moves an `mcp__` name to another server
  between the question and the answer, the approved call runs there. *From:*
  the MCP server names. *Done when:* the deferred call records the tool's
  owner (`call_owner`) and the gate asks again if it differs on the resume.
- **A call to a reserved tool is asked before it is refused.** In the manual
  mode the user is asked to approve an `mcp_call_tool` on the tool a canonical
  name reserves (`web_search_exa`), which the handler then refuses with "call
  `web_search`". *From:* the MCP server names (one way to search). *Done when:*
  a pure `before_tool` gate in the MCP capability denies it, so the call is
  refused before any prompt.

## Left by sessions in the sidebar (#517)

- **`Show all (N)` counts what the sidebar reads, not what is stored.** A
  workspace's saved sessions are read fifty at a time (`sessions::LIST_LIMIT`,
  which asks the store for four times as many each round until fifty are of the
  folder), so `N` stops at 50 where the store keeps up to 500. Search and the
  palette still reach every session.
- **The row's menu and rename have no live check by a person.** The headless
  suite drives them (`tests/screenshots/sidebar.rs`); the macOS key handling of
  a focused row (`⏎`, `⌘⌫`), the tooltip's delay and Reveal folder (Finder) are
  for a look in `just run-app`.
- **The strip's drag and double click** (#519) cannot be checked headless:
  the handlers are tested (a double click asks for the zoom, a toggle's press
  is not the strip's), but that the window follows a press-and-move and that a
  double click zooms or minimizes as the system's setting says is for a look in
  `just run-app`.
- **The title row's buttons (the sidebar's toggle, Back and Forward)** may lose
  their clicks to the window-drag area on macOS (the bar moves the window on a
  press); the headless test clicks them, a person must.
- **Back and Forward from the trackpad**: the mouse's back and forward buttons
  and the three-finger swipe between pages (when the system sends it as a swipe
  event) arrive as navigation presses and are heard; the two-finger swipe
  arrives as a scroll and is not. `⌘[` cannot be typed where `[` needs `⌥` (some
  layouts). A look in `just run-app`.
- **Leaving the rename field cancels it** (only `⏎` saves). Saving on blur is
  a one-line change in `Shell::on_rename_input` if people expect it.

## Left by the file dialog (#525)

- **The terminal's `@` picker still lists one row and cannot select several.**
  The dialog's selection, filter and folder navigation are
  `agent::file_picker::Picker`'s (`open_dialog`, `toggle`, `enter`, `leave`),
  so the terminal could drive them; it does not, because an inline list has no
  checkbox column to show a selection in.
- **The filter is not an input field.** It is drawn and edited like a
  popover's filter (typing, backspace): no selection inside it, no paste. A
  `space` in a name cannot be typed (it selects); a path with a space is found
  by the part before or after it.
- **A pasted `@path` that starts a word opens the dialog** with that text as
  its filter; `esc` closes it and writes the text back, and the same mention
  stays closed.

## Left by the sessions sidebar (epic #533)

- **Pin, after #539.** Pin was decided yes on #539 and is built: the memory
  capability keeps it, a pinned session moves to the app sidebar's Pinned
  section under Needs you (`app.md` §7), the TUI's `/resume` and ACP's lists put it first.
  Left out: a pin command in the terminal and for an editor (`/pin`, `/unpin`
  over `agent::sessions::pin_current`), `Pin N sessions` on a selection's menu,
  and arranging pins by hand (they keep the order they were made in).
- **Worktrees: not now** (#538). A worktree whose base is another branch (a
  picker), handing a session over between the folder and a worktree (Codex), a
  pull request from the pane.
- **A workspace that is a folder inside a repository** (a monorepo's `app/`):
  the worktree is a checkout of the whole repository and the session starts at
  its root, not at `<worktree>/app`; `git rev-parse --show-prefix` says where.
- **A worktree folder opened with `⌘O`** as a workspace of its own is listed
  twice (its own sessions match it and its owner) and `Fleet::close` forgets its
  config when its last agent closes though the sidebar still holds it: fold it
  into its owner at `⌘O`, or match only `of_cwd`'s owner.
- **A Gates tab in the review pane** (the sessions proposal's §6, with #533):
  `verify`, `check`, `test` and `lint` run from the pane with their output, so a
  session's work is checked where it is reviewed, beside Steps and Changes. It
  needs the shell card's recorded run, so it belongs to a proposal of its own
  once the sessions are in use.
- **Two workspaces with the same folder name** (two `app` folders under
  different parents) read the same in a By time row's meta and in the
  `⌃⇥` chooser; the sidebar's header has the same ambiguity. The path's parent
  would tell them apart where it matters.

## Left by projects (epic #612)

- **A save takes `projects` whole; two processes editing it at once lose the
  earlier write** (`save_config_to_path`, "Not guaranteed"): the list has no
  three-way merge as the providers have. *From:* #613. *Done when:* a save
  merges the list by primary against what it read.
- **A tool's spill is kept in the first source only**
  (`agent::tool_offload`, `workspace_dirs.first()`): a long result of a read
  in another source is spilled, and indexed, under the session's folder, with
  the session's other files; its freshness basis is read wherever the path
  is. Nothing has been seen to go wrong with it. *From:* #614. *Done when:* a
  test reads a long file of a second source, changes it, and the spill is
  told as stale.
- **A source folder is trusted as the user's record**: a source later
  replaced by a symlink grants what the link points to, as the first folder
  already does (`workspace_fs` canonicalizes each root). *From:* #614 review.
  *Done when:* a root is pinned by what it named when the session started.
- **The app's project dialog has no Delete**: a record is removed by taking
  its entry out of `projects:` in the home's `config.yaml`
  (`agent::project::remove` is there for it). *From:* #616 ([app.md](design/app.md)
  §9.20). *Done when:* Edit project has a Delete that asks, then calls
  `project::remove` through the saver, and the workspace takes its folder's
  name again.
- **A running session keeps the folders it started with**: after a project
  is saved the session in front says the sources apply to new sessions; the
  io capability's roots are fixed per session (`capabilities/io/src/state.rs`).
  *From:* #616. *Done when:* a running agent can be handed new roots between
  turns, or the decision to keep them fixed is recorded in projects.md.

## Left by file tools beyond the workspace (2026-11-05)

What the gate now decides for the file tools beyond the workspace is in
[approvals.md](design/approvals.md#beyond-the-workspace).

- **A parent folder's `.lulu` is not protected**: the file tools now write
  where the gate lets them, so a `.lulu/config.yaml` in a parent folder,
  which `find_project_config` can pick up, is an ordinary write beyond the
  workspace, and an allow for the session covers its folder. *Done when:*
  `guard_paths` names a parent `.lulu` that `find_project_config` would read
  as protected, and a write there asks as `write_protected`.
- **A folder rule cannot be widened from the question**: allowing a write
  in `/data/reports/2026` covers that folder only, and a write in
  `/data/reports` asks again. *Done when:* the question offers the folder
  above as well, or the decision to key by the file's folder alone is
  recorded in approvals.md.
- **A write beyond the workspace is in the working set for the session
  only**: the record on disk drops a line naming a path outside the
  workspace on load, so a resumed session no longer lists or reverts it.
  *Done when:* the record keeps such a path as trusted when the session's
  own write put it there, or the decision is recorded in sessions.md.

## Web search as plugins (epic #763, milestone 23)

Browsing left the tree as `lulu-chrome` and `lulu-playwright` (epic #726), and
web search as `lulu-tavily`, `lulu-exa` and `lulu-brave`
([plugins.md](design/plugins.md#first-party-plugins)). Lulu ships no search
provider. What is left:

Decided, so the question is not asked again:

- **`web-fetch` stays in lulu.** Its SSRF policy (only `http` and `https`,
  local and metadata addresses refused, every resolved address checked and the
  connection pinned to the checked ones, every redirect hop checked again, a
  body and a text cap, binary refused) is code lulu enforces itself. The
  egress proxy sees hosts, not bodies, so the caps and the binary refusal
  would be a vendor server's to keep, and the proxy allows loopback by rule
  where `web_fetch` refuses it. *From:* #726, #763.
- **`vision` and `code` stay.** `code` binds `io`'s code-intelligence
  resource. `vision` overrides only `tools`, but its tool makes its own model
  call, and a plugin has no model access and gets no provider key. *From:*
  #763.
- **DuckDuckGo is dropped.** `lulu-duckduckgo` wrapped duckduckgo-mcp-server,
  which scrapes DuckDuckGo's search page. DuckDuckGo answers it with an HTTP
  202 challenge, to httpx and to the curl_cffi fallback alike, so every search
  came back empty, and the server reported the block as "no results", which
  sent a weak model searching again. Keeping it working would mean keeping
  ahead of DuckDuckGo's bot detection. Its live check is not done.
  *From:* #763.
- **LangSearch is dropped.** No vendor server was checked. If anyone wants it,
  it is a plugin by the same pattern. *From:* #763.
- **`instant_answer` and `find_similar` are gone with no replacement.** Exa's
  server has no `find_similar` tool any more, and DuckDuckGo's instant answer
  was lulu's own. *From:* #770.
- **With no search plugin the model has no web search.** There is no fallback
  and no `web-search` slot. *From:* #763.
- **The alias carries the contract's read-only flag, so a search asks for no
  approval**, whichever plugin serves it. On purpose. *From:* #766.

Open:

- **Live checks of the three search plugins, by hand** (#767, #768, #769):
  a real search through each of the plugins' own servers, a host the
  proxy refuses, a missing key (refused, with where to set it). The offline
  half is
  `capabilities/plugins/tests/parity_search_plugin.rs`. #781's sandbox has not
  been run live with a search plugin's `node` server. *Done when:*
  each plugin's search is run once through the real run loop, and the result
  is recorded in plugins.md.
- **Tavily's hosted remote.** Tavily offers a server over HTTP with a Bearer
  header. It could be a `streamable-http` server of `lulu-tavily` once a
  plugin's `secrets` can name a remote server: today a secret is refused for
  one (lulu sets a secret only in a server it spawns,
  `capabilities/plugins/src/discovery.rs`), and only a user's own server's
  `bearer_token_env` reads the credential store. *From:* #767.
- **Key edits wait for the turn in the TUI's MCP sheet.** That sheet, and the
  Keys form `ctrl+e` opens, is read-only while a turn runs (`edits_mcp`); the
  Plugins sheet and ACP apply a key mid-turn. *From:* #765. *Where:*
  `clients/cli`, the MCP sheet. *Done when:* a key edit is allowed mid-turn
  there, as it is in the Plugins sheet.
- **Keys are not in the settings search index** of the app. *From:* #765.
  *Where:* `clients/app/src/views/settings/index.rs`. *Done when:* searching a
  key's label (`Exa API key`) finds its row.
- **ACP's protocol tests read the real `~/.lulu` global plugins**, as the
  `/plugins` ones always did. *From:* #765. *Where:*
  `clients/acp/src/protocol_tests.rs`. *Done when:* they run against a scratch
  home.
- **The slot-group UI has no live slot.** Single-candidate slots (`approval`,
  `io`, `web-fetch`) show no chooser; the machinery (`Row::Group`,
  `toggle_slot`, `members_of`) is kept for a host that registers a second
  candidate and is driven by a fake slot in tests. *From:* #770. *Done when:*
  a slot gains an alternative, or the machinery goes.
- **A host capability's own `web_search` never serves.** With no plugin owning
  the name the bundle withholds it; with an owner it is kept, and once the
  owner's server publishes the alias the rebuild fails on the name collision
  (`ToolNameCollision`). Nothing in lulu offers one today. *From:* #770. *Where:* `sdk/agent/src/bundle.rs`,
  `withheld_by_ownership`. *Done when:* a host's tool of a canonical name is
  withheld whoever owns the name, or claims it like a plugin, with a test.

## Left by plugins (epic #713, milestone 21)

How plugins work is in [plugins.md](design/plugins.md); the page for authors is
[docs/plugins.md](plugins.md).

Not built on purpose:

- **`mode: server`.** One long-lived process per plugin, the same messages
  newline-delimited over a kept-open pair of pipes, as an MCP server. It is
  reserved in `hooks.json`: the hook loads, shows as "not supported yet", and a
  gate in this mode denies every call in its phase. It is the answer to the cost
  of an interpreter's start on `before_tool` (`docs/plugins.md`, "What it
  costs"). *From:* #713, decision 3. *Where:* `capabilities/plugins/src/runner.rs`.
  *Done when:* a plugin's handler runs unchanged in both modes, with a test that
  a server that dies fails closed.
- **Per-hook switches.** The switch is per plugin. A user who wants one hook of a
  plugin off today edits the plugin. *From:* #713, decision 7. *Where:*
  `capabilities.plugins.off`. *Done when:* a reason is recorded and the sheet
  shows each hook's switch.
- **Model-backed hook types, more events, hot reload.** A hook that is itself a
  model call needs the stateless side-agent path; Claude Code's other events
  arrive when the `Capability` trait has them; reload goes no further than
  `/plugins reload`. *From:* #713 "Out of scope".
- **The hook contract is not proposed upstream.** Nothing in it is lulu's
  (`protocol`, JSON-RPC 2.0, the fail-safe rule, `plugin/describe`) so it can go
  to the Agent Plugins TSC once it has shipped. *From:* #713, decision 12.

Left by the reviews:

- **An async hook that checked the shutdown flag just before it was set can
  start after the kills.** A narrow race. *From:* #718. *Where:*
  `capabilities/plugins/src/runner.rs`, `capability.rs`. *Done when:* the start and the flag
  are checked under one lock, with a test.
- **A session allow rule keyed by tool name could cover a plugin tool** that
  took the exposed name of a user server that was down. *From:* #720.
- **`McpCapability::test_server` reads plugin folders on the async thread.**
  *From:* #720.
- **A plugin server's `env` may override `PATH`.** *From:* #720.
- **The plugins sheet discovers and hashes the pinned plugins three times when
  it opens**, and each rebuild discovers twice and hashes each pinned project
  plugin twice (skills asks first). Capped at 64 MiB a plugin. *From:* #719,
  #722. *Done when:* discovery is cached by folder, if it shows in a profile.
- **Two hooks running at once can restore the turn's phase word early.**
  *From:* #722. *Where:* `HookStatus` (`capabilities-core`).
- **An update is two renames.** A session that discovers in that instant sees the
  plugin missing; an atomic swap needs `unsafe` or a libc call. *From:* #723.
- **git's helpers are not killed on the 180 s clone timeout**, only git is.
  *From:* #723.
- **Crash leftovers `.install-*` and `.old-*` in a plugin root are never
  cleaned.** Discovery skips them. *From:* #723.
- **The real-hook probe cases are tested through the SDK, not through the `lulu`
  binary**, because `test_hook` is another package's binary. *From:* #723.
- **A project plugin's `PLUGIN_DATA` is keyed by name alone**, so two
  workspaces' project plugins of one name share it. *From:* #723.
- **`install::search` is synchronous.** *From:* #723.
- **The example plugin's binary is built and copied by hand.** There is no
  `lulu plugin build`; the README of `examples/plugins/redact-paths` gives the
  commands, and `lulu plugin add` of the folder copies the crate's sources too.
  *From:* #724.
- **A child spawned at the wrong instant can inherit the egress proxy's
  listening socket on macOS.** The cause is likely, not proven: the socket is not
  made close-on-exec atomically (`socket()`, then a separate `ioctl`), and Rust
  spawns children with `posix_spawn`, so a child spawned (by another session or
  another test in the process) between the two keeps the listener open after
  `EgressHub::shutdown` has closed ours. The inherited socket never serves
  there, but the port stays open until that child exits, and a plugin's own
  child could in principle accept on it. Stress runs of
  `a_server_that_asks_is_spawned_with_the_live_proxy_and_two_plugins_share_it`
  found the port connectable but silent after `shutdown` 6 times in 280 runs of
  the test binary, ten at a time, which is what this predicts; no descriptor
  was inspected. The tests now ask the port a question (a `CONNECT` to the proxy
  itself, which a live proxy refuses at once) rather than expect a refused
  connect. *Where:* `capabilities/plugins/src/egress.rs` (the listener), and
  wherever children are spawned: `capabilities/plugins/src/runner.rs` and
  `capabilities/mcp/src/transport.rs`. *Done when:* children are spawned so they
  cannot inherit it (close the inherited descriptors in the child, or
  `POSIX_SPAWN_CLOEXEC_DEFAULT` on macOS), with a test that a child spawned
  while the proxy runs holds no descriptor on its port.

## Left by the tool metadata for local models (2026-11-10)

*From:* the changes that reworked the tools' model-facing text and added its
guard ([tool-metadata.md](design/tool-metadata.md#what-a-test-pins)). Each is a
limit that was known and left, with the reason under it.

- **Under OpenAI strict tools an optional argument with a non-null `default` is
  sent as required and not nullable**, so the model must send a value. For
  `bash.timeout` (default 30) and `web_search.max_results` (default 10) that is
  a number to invent; for `history_lookup.value` (`""`), `text_search.regex`
  and `case_insensitive` (`false`), `repo_map.languages` (`[]`) and the
  `arguments` of `mcp_call_tool` and `mcp_get_prompt` (`{}`) the empty value
  does what leaving it out does. *Where:* `strictify_schema` in
  `sdk/providers/src/openai/strict_schema.rs` (the `serde_defaulted` case).
  *Why left:* strict tools are off by default for a local endpoint
  (`providers::strict_tools_default`), the target of these tools, so it reaches
  a model only on OpenAI's own cloud or where the user turned them on.
  *Done when:* such an argument is sent nullable, or the tools carry
  no schema `default` for it (as `ast_search.limit` and `search_tools.query` do),
  with a test over every registered tool.
- **`search_tools` is a word search.** It splits camelCase only at a lowercase
  letter followed by an uppercase one, so `HTTPServer` is one token (`httpserver`)
  and a query `server` does not find it by that name; and what a query loads
  depends on the catalog (a word is common when it matches more than half of
  the hidden tools), so the same words load different tools with a browser
  server connected ([the page](design/tool-metadata.md#search_tools)). *Where:*
  `tokens` and `find` in `capabilities/tool-search/src/lib.rs`. *Why left:* no
  model's query has been seen to miss a tool for it, and a rule change moves
  what every query loads, which `the_acceptance_queries_on_a_real_catalog` and
  the design page pin. *Done when:* a case where a model's query missed a tool
  it needed is seen and the rule is changed for it.
- **Search hits from a second source folder repeat its absolute path on every
  line.** The path the file tools take for a place outside the primary root is
  absolute, and each `text_search` and `ast_search` line carries it. *Where:*
  `ResultPaths::name` in `capabilities/io/src/tools/result_paths.rs`. *Why
  left:* the file tools take a relative path from the primary root only, so an
  absolute path is the one spelling a model can send back as it stands for a
  second folder. *Done when:* a result groups such hits under one path, or the
  file tools take a folder-relative spelling.
- **On Windows a hit line for a file outside the primary root starts with a
  drive letter and a colon** (`C:\src\a.rs:3: text`), so splitting a line at its
  first `:` gives `C`. Nothing on Windows has been run. *Where:* the same
  `ResultPaths::name`, and `file:line: text` in `text_search` and `ast_search`.
  *Why left:* nothing on Windows has been built or run, so the reading of such
  a line has no evidence to change it by. *Done when:* the line format or the
  model's reading of it is checked on a Windows machine.
- **`web_fetch` cannot fetch past 50,000 characters, and its description does
  not say that a response over 8 MiB is refused.** A page is cut at
  `DEFAULT_MAX_CHARS` with a `next` that says the rest cannot be fetched, and a
  body over `MAX_BYTES` (8 MiB) is an error (`response too large`) that the
  description is silent on. *Where:* `capabilities/web-fetch/src/fetch.rs`,
  `tools.rs`. *Why left:* the cut keeps one result inside the context budget,
  a `start` offset would add an argument to a tool no live check has needed it
  on, and the 8 MiB refusal is rare enough that its words were not worth the
  tokens of every load. *Done when:* a `start` offset exists, or the
  description names the limit and a test ties its number to `MAX_BYTES`.

## Left by the prompts for local models (2026-11-10)

*From:* the change that made the static prompt say only true things and gave
every refusal one shape ([system prompt](design/system-prompt.md)). Each is
something seen in the traces and left.

- **A `summary` still carries the instruction in three results**: the folded
  `repo_map` digest, the `write` shrink note and `search_tools`. The model is
  told to take facts from `data` and the next step from `next`, and an `ok`
  result has no `next`. *Where:* `capabilities/io/src/tools/repo_map.rs`,
  `write.rs`, `capabilities/tool-search/src/lib.rs`. *Why left:* only a
  `truncated` result carries a `next` today. *Done when:* an `ok` result may
  carry a `next`, and these three put the instruction there.
- **The turn markers (`<turn_cancelled>` and the like) stay in the saved
  conversation and nothing tells the model what they are.** *Where:*
  `TURN_MARKER_TAGS` in `sdk/capabilities-core/src/turn_markers.rs`. *Why
  left:* no rule has been written for them and the prompt is sized by bytes.
  *Done when:* a one-line rule names them, or they are taken out of what the
  model reads, with the request-size pin updated.
- **An email in the user's own message is redacted before the model sees it,
  so the model cannot use it.** *Where:* the request-boundary scrub in
  `sdk/redaction`. *Why left:* the engine does not tell a person's own words
  from a file's, and `email` is one of its structured rules. *Done when:* a
  decision is recorded: the user's own message is left unscrubbed for the
  email rule, or the loss is accepted.
- **A `grep -r` or `find` through `bash` reads lulu's own `.lulu/sessions`
  journal.** *Where:* the shell's read paths (`capabilities/io`), beside the
  hidden-files rule in the prompt, which `read` and `text_search` follow and a
  shell line does not. *Why left:* the OS sandbox lets the shell read the
  workspace, which holds the journal. *Done when:* a shell line that searches
  the whole workspace leaves the journal out, or a decision to accept it is
  recorded.
- **Whether to tell the model to write inline code to a file first is an open
  decision.** Inline Python was 88% of the denials in the traces. *Where:* the
  script rules in `capabilities/permission/src/policy/scripts.rs` and the
  denial words in `sdk/agent/src/denial.rs`. *Why left:* it is a policy
  decision, not a wording one; the denial already says why the call did not
  run and to do the task another way.
  *Done when:* a rule is added and its effect on the denial rate is measured,
  or the decision not to is recorded.

## Left by Settings › Appearance

*From:* the appearance work on Settings › Appearance ([app.md](design/app.md)
§4, §10 and §11). Each is something the work chose not to do yet.

- **A code font.** The look sets the window's face only: code stays in Geist
  Mono, and the Font select says so. *Where:* `theme::Look` (one `Font`), the
  `MONO_FONT` constant and `mono(cx)` in `clients/app/src/theme.rs`, the Font
  select in `clients/app/src/views/settings/appearance.rs`. *Why left:* a second
  face setting doubles the select and the boards, and a code face must keep the
  one-pixel-under-the-text size rule (`Slot::code_size`). *Done when:*
  `app.appearance` holds a code font, a row chooses it, the code slots draw it,
  and the references are read.
- **A veil over the refused background zone.** The colour picker's square shows
  the part of it that a background's mode refuses in full colour; the handle
  stops at the edge of that zone but nothing marks it (dark: most of the upper
  square, the greys above a brightness of about 0.35). *Where:* `square` in
  `clients/app/src/views/settings/picker.rs`, over `Hsv::served` in
  `clients/app/src/theme/picker.rs`. *Why left:* a veil is a second paint over
  the gradient, and the zone's edge is only worked out per hue. *Done when:* the
  refused part of the square is veiled in both modes, the served part is not,
  and the Accent picker board is read with the veil.
- **Coalescing the live preview per frame.** Every change of the picker puts its
  colour in force at once in every window (`preview_pick`, then `preview_look`).
  *Where:* `preview_pick` in `clients/app/src/views/settings/picker.rs` and
  `preview_look` in `clients/app/src/views/settings/appearance.rs`. *Why left:*
  no drag has been seen to lag. *Done when:* a drag that does lag is measured,
  and its changes made in one window frame each (`window.on_next_frame`), with a
  test that a run of moves puts in force once per frame.
- **Quitting with `⌘Q` loses a pick held by a key.** A colour put in force by an
  arrow still down is saved when its key goes up, when the picker closes or when
  the sheet closes (`leave_for_close` in
  `clients/app/src/views/settings/mod.rs`), but `⌘Q` does not run that path, so
  the pick is lost like a half-typed field. *Why left:* quitting drops every
  unsaved field alike. *Done when:* quitting saves a pick in force, with a test
  that holds a key and quits.
- **Closing the picker to reach a covered row's dot.** The open picker covers
  the rows next to its own (below it, or above it where it hangs over its
  pill), so their dots cannot be pressed to move it there: a close comes first
  (a press outside it). *Where:* `panel` in
  `clients/app/src/views/settings/picker.rs`. *Why left:* a picker that moves
  from row to row needs its place decided with the page's scroll. *Done when:* a
  press on a covered row's dot moves the picker to that colour, with a test on
  the Background and Foreground rows.
- **A fifth preset.** Four ship: Lulu, Tokyo Night, Catppuccin and Flexoki. The
  candidates rejected so far, and why a test would show it: Rosé Pine has no
  green or blue for `ok`, `mode_manual` and `mode_auto` (its teal and cyan are
  the hues of "done" and "info"); Gruvbox's blue and purple fall outside the
  `mode_auto` and `ahead` bands; Solarized's accents sit near 3 to 4:1 on both
  grounds and its `muted` near 2.8:1; One Dark's `muted` is 3.9:1 and One Light
  has no violet; GitHub's white `bg` and `surface` cannot rise and the name is a
  trademark; Nord has no official light variant. *Where:* a variant of
  `ThemePreset` in `sdk/config/src/schema/app.rs`, an `Entry` and a row in
  `entry` in `clients/app/src/theme/presets.rs`, and a NOTICE section. *Why
  left:* no palette has been picked. *Done when:* a preset whose two variants
  are official and MIT-compatible fills every role in its band and passes
  `each_role_means_the_same_in_every_set` and `every_set_reads`, which run over
  every preset.
- **Status colours as small text under 4.5:1 in the light sets.** The floor
  tests hold each status colour at 3:1, the floor for a graphic. As text they
  fall short in light: Lulu light `ok` is 3.88:1 on `bg`, `warn` 4.11:1 (4.29:1
  on `surface`) and `mode_manual` 4.45:1; the Latte and Flexoki light sets are
  similar. *Where:* `Tokens::light()` and the presets' light palettes,
  `every_set_reads` in `clients/app/src/theme.rs`. *Why left:* darkening a light
  status colour changes every board that draws it. *Done when:* each status
  colour set as text reaches 4.5:1 on `bg` and `surface` in both sets, or the
  text is drawn in `text` with the colour only as a mark; the boards are
  re-blessed and the diffs read.
- **`muted` on `sunk`.** The floor holds `muted` on `bg` and `surface`, not on
  `sunk`, where the sidebar and the pane are drawn. Lulu light `muted` is
  4.24:1 on `sunk` (`#717379` on `#f2f2f3`); dark is 5.63:1. *Where:*
  `every_set_reads` in `clients/app/src/theme.rs` (its list of grounds), and the
  light `muted` in `Tokens::light()`. *Why left:* the light `muted` was raised
  once already, and raising it again moves the light references. *Done when:*
  the test adds `sunk`, `muted` reaches 4.5:1 on it in both sets, and the
  references are re-blessed and read.
- **Icons and fixed widths do not follow the text size.** At 13 to 17 px the
  text grows and the icons do not: they stay 14 px, and the icon-only boxes stay
  22 to 30 px. The widths stay too: the sidebar at 260 px
  (`WIDTH` in `clients/app/src/views/sidebar.rs`), the Settings and Help
  sheets' 220 px section list (`SECTIONS_WIDTH` in
  `clients/app/src/views/shell/sheet.rs`, where a name wider than it is cut
  short at 17 px: "Editor and notifications"), the Help sheet's 64 px key
  column (`KEY_WIDTH` in `clients/app/src/views/help.rs`), the 150 px choice
  labels in `clients/app/src/views/settings/kit.rs`, and the thresholds that
  change a layout, the sheet's fill below 760 px (`FILLS_BELOW` in
  `clients/app/src/views/shell/sheet.rs`) and the tray's narrow case below
  620 px (`NARROW` in `clients/app/src/views/tray.rs`). *Why left:* each is a
  layout decision made at the default size, and each needs a board at 17 px to
  read. *Done when:* the widths and thresholds take the size from `TextSize`,
  the icon boxes grow with the text, and the large boards show no clipping.
- **Sizes above 17 are not offered.** The Font size row stops at 17
  (`TextSize::MAX`), and the boards are drawn only at 13 to 17 px. *Where:*
  `TextSize::RANGE` in `clients/app/src/theme.rs` and the row's items in
  `clients/app/src/views/settings/appearance.rs`. *Why left:* the fixed widths
  above overflow first. *Done when:* those widths scale, the range is raised,
  and a board at the new top is read.
- **Library input text is under the 12 px floor.** The `Input` and `Select` of
  gpui-component set their text in rems (`text_sm`, 0.875 rem), so at the
  default it is about 11.4 px, under the 12 px floor, and at 17 px it is about
  14 px. This is read from the library's source, not measured in a board.
  *Where:* the rem in `theme::rem` (`clients/app/src/theme.rs`), and the Input
  and Select uses in `clients/app/src/views/settings/`. *Why left:* the
  library sets the text, and the rem also sizes every other box, so changing
  it moves all of them. *Done when:* the input text is measured on a board at
  12 px or more at the default size, and the boxes still hold a control
  (`space::control`).

## Left by the gate refusals shown as held

*From:* the change that holds the weak-model gates' refusals with a kind
([weak-model guards](design/weak-model-guards.md), "A call lulu held is shown
as held").

- **Your own `!pip install` of a name the registry lacks is a red denial in
  words written for the model.** A frontend's shell run is gated as `bash`,
  so grounding's package check judges your command too, and `run_shell` turns
  the refusal into `ShellError::Denied(reason)`, dropping its `held` kind; the
  app (`review::shell_ended`, the one frontend that runs `!cmd` through the
  gate) then shows the model's text ("take it out of the command, then run the
  command again") as a failure. *Where:* `sdk/agent/src/bundle.rs`
  (`run_shell`), `clients/app/src/review.rs`. *Why left:* it predates the
  change and needs a choice: skip the package check for a command you typed
  (the guard is for a model's made-up names), or carry the kind through
  `ShellError` to the app. *Done when:* one of the two is decided and built,
  with a test that `!pip install numpyy` no longer reads as a failure in the
  model's words.
