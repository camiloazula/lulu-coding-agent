# Architecture: layers and crates

How the workspace is laid out, what each crate owns and why the pieces are
shaped as they are. The rules are in [GUIDELINES.md](../../GUIDELINES.md),
which links here for their detail.

## The layers

The Cargo workspace has three folders:

- `clients/` holds the frontends: `cli` (the `lulu` terminal UI), `acp` (the
  Agent Client Protocol server for editors) and `app` (the desktop app).
- `sdk/` holds what a client builds on: the model interface, the providers,
  the agent and its contracts.
- `capabilities/` holds the features. A capability's folder drops the
  `capability-` prefix of its crate name.

`clients/cli/tests/architecture.rs` enforces the layers:

- A client uses only `agent` (it re-exports the rest) and `lulu-sdk` from
  `sdk/`, and may use `capabilities/` for the instances it holds itself (the
  app holds memory, mcp and permission) and for what it shows of one (its
  Skills sheet reads skills); an example agent that builds on `lulu-sdk` uses
  nothing else.
- `sdk/` uses only `sdk/`, bar `lulu-sdk`.
- Capabilities never use `agent` or `providers`.
- Only `lulu` uses a client (`acp`); the app uses none.
- Nothing in `sdk/` implements `Capability`.
- The seven crates `capabilities-core` is built on keep the arrows below,
  and nothing but the core and the seven names one of them in its manifest.
- Each capability crate keeps the layout of
  [A capability crate](#a-capability-crate).
- Only `lulu-app` reaches a GPUI crate, directly or through another member,
  anywhere in the resolved graph.

`capabilities-core` is built on seven crates, its parts, and re-exports
each whole under the names it has always exported, so a caller has one
import path, `capabilities_core`, and the macros' `capabilities_core::` paths
hold. Each part names only the workspace crates its arrow lists
(`clients/cli/tests/architecture/core_parts.rs` holds the table):

- `shell-syntax` -> `model`
- `tool-types` -> `model`, `shell-syntax`
- `session-state` -> `config`, `poisoned-lock`
- `workspace-files` -> `model`
- `shell-jobs` -> `session-state`
- `context-store` -> `model`, `session-state`, `shell-syntax`, `tool-types`,
  `workspace-files`
- `integrations` -> `config`, `model`, `tool-macro`, `tool-types`
- `capabilities-core` -> the seven, `config`, `model`

The seam to understand first is **agent -> capabilities**.

## The crates

- `model` - the provider-agnostic abstraction (`Model` trait,
  `Message`/`Part`/`Tool`, streaming). No vendor code.
- `providers` - the **`anthropic`** and **`openai`** HTTP backends, serving any
  number of named providers. `InstrumentedModel` adds telemetry at resolve
  time. Decoders log every stream piece they skip.
- `agent` - the agent, in four layers, outermost first:
  - `op_loop.rs` - the op loop (the session layer) and the type frontends talk to.
    `agent::Agent` takes `AgentOp`s in and emits `AgentEvent`s out: the op
    queue in front of one bundle (cancel, inline approvals, model switching,
    shutdown). Its op loop (`serve`) takes one op at a time (`next_op`) and
    serves it in `serve_op`, which calls one method for each op (`Compact`,
    `RevertChange`, `RunShell` and `Slash` go whole to theirs, which takes the
    op apart); an op that arrives while a turn, a compaction, a revert or a
    shell run waits is answered by `serve_busy_op`, and `Cancel`,
    `CancelDenied`, `NewSession` and `Shutdown` stop that work as an
    `Interrupted`. Both tables are in `op_loop/serving.rs`. What the agent
    holds between ops is in parts, each beside its flows: the approvals
    (`op_loop/approval.rs`), the held ops (`serving.rs`), the turn in
    flight (`chat_turn.rs`), the limits' readings (`limits_reading.rs`), a
    rebuild (`rebuild.rs`), the watches (`change_watch.rs`). It holds no
    session and no conversation: every op that touches a conversation names
    it by session id, and the bundle derives that session's capability
    context from the id (`AgentBundle::session_context`) and loads and saves
    its transcript.
  - `conversation.rs` - the bundle's conversation layer: it loads a session's
    transcript, runs a turn over it (`AgentBundle::run_turn`), records the
    durable pair (`record_turn`, `save_turn`), measures the context gauge, and
    prepares compaction passes. A turn's types, from its `TurnRequest` to
    its `TurnRecord`, are in `conversation/turn_record.rs`.
  - `bundle.rs` - the `AgentBundle`: the runner and the capabilities, as
    `bundle/build.rs` assembles them (`build_bundle`).
  - `run.rs` - the run loop: `Runner` (in `run/api.rs`, beside its entry
    points) and `RunnerBuilder` (in `run/api/runner_builder.rs`), and
    `driver::drive`, which takes one run from its start to its end,
    streaming `RunEvent`s. `open` starts the run (an `OpenRun`, which holds
    the run's state and its event sink); each iteration is
    `iteration_stages`, its stages in order (the iteration budget, the request,
    a thinking stop, an overflow, the final report, a reply cut at the
    length limit, a truncated stream, a stream error, a call written as
    text, then a text answer, a finish call or a tool batch), each going on
    to the next or leaving the loop with a `LoopNext`; and `close` turns the
    run's `Ending` into its terminal events, its journal line and its
    result: a `RunOutcome` (how the run ended, its messages and what it
    spent), or the error of a run that failed, wherever it failed.
    `Runner::run_request` runs a `RunRequest` and returns that result as an
    `RunResult`, its output decoded; with `RunRequest::resume` it
    continues a deferred run.

  Beside the layers sit the operations every frontend shares, with no screen
  in them, so the terminal and the app consume one copy (a client keeps how a
  thing looks and which key reaches it, and nothing else;
  [frontends.md](frontends.md)). Beside the four layers, the crate's root
  holds them in these groups:
  - `turn/` - the turn reducer, `Transcript`: `AgentEvent`s in, blocks and
    turns out, with the diff model (`turn::diff`) and the detail view's
    behaviour (`turn::detail`, with `turn::job`, which ties a `wait` or a `stop` to the
    job it is about). The one place a turn's rules live. `Transcript`
    (`turn/transcript.rs`, whose `apply` calls a function per family of
    events) keeps each of its parts in the file of the part's methods: the
    reply so far (`ReplySoFar`, `draft.rs`), the steps' calls (`StepCalls`,
    `step_calls.rs`), the turns and their marks (`turns.rs`, with
    `turn_view.rs` for one turn as a frontend lists it) and the blocks it
    releases (`release.rs`). Its trace's record is cut by what it does:
    `trace/record.rs` and `trace/record_events.rs` write each event of a
    turn (`NewNode`), `trace/book.rs` keeps what the recorder holds across
    turns (`TraceBook`), `trace/saved.rs` writes a turn to disk and
    `trace/replay.rs` reads one back (`ReplayedTurns`).
  - `input/` - what a person types and picks. `typed` and `paste`: which
    characters of a line are a command, a path, an image chip or a held
    paste, what a long paste becomes when sent, and the messages sent that
    `↑` and `↓` walk (`input::typed::SentHistory`, both composers');
    `field` - a one-line field with a caret (a sheet's filter, a field being
    edited, the detail view's search) and what each typing key does to it;
    `sheet` - the list inside a sheet (`input::sheet::List`): its rows, behind the
    client's own row type (`ListRow`), the filter and how it matches, and
    where the focus rests and moves;
    `file_picker` and `at_expand` - the `@` picker's files, rows, mention and
    what a choice writes; `question` and `ladder` - an approval's choices and
    what a deny settles, and the order `esc` takes.
  - `commands/` - the builtin commands, one table for every frontend, and
    what they do with no screen: `shell` (a `!cmd` run and what saving it
    sends), `aside` (the side question and its card), `plan` (what a typed
    `/effort`, `/thinking`, `/profile` or `/resume` asks; `/mode` needs the
    permission capability, which the SDK does not use), `fuzzy` (the
    palette's matching), the reports of `/status` and `/context`,
    `sandbox` and `security` (what `/sandbox` and `/security` take, do and
    say, once for every frontend), and `project`: which project a folder is
    (`Project::find`: by its primary folder or a worktree of it, else the
    folder alone), the folders a session in it works in
    (`Project::sources`), the entries of the user's `projects:` it skips and
    why, and the edits the app's dialog makes;
    [projects.md](projects.md).
  - `settings/` - what the settings screens edit and how it is written:
    `config_writer`, the serialized writer of the user's `config.yaml`, and
    `apply_config_change` (clone, save, swap), which picks no location (the
    client passes the path); `provider_ops`, which creates, renames,
    re-points and deletes a provider, saves its key (a `KeyJob` runs the
    keyring off the event loop, with its undo), keeps the address-bound key
    rule and runs the connection test, each answering with an `Effect` the
    frontend carries out; `provider_form`, the form's fields and words
    (`Form`), the model both clients drive; `model_ops`, the live model list
    of each provider and the sampling settings of the model in use;
    `choices`, the effort groups and their locked rows; `project_config`,
    the config of a folder for a frontend with several workspaces and the
    notices for what its project config may not set; and `capability_rows`,
    `mcp_config` and `settings_fields`, the rows of the capabilities, MCP
    and logging settings, shared by the TUI's sheets and the app's Settings
    sheet.
  - `present/` - every sentence a client says, and the width and label
    helpers they share (`present::text`); `start_notices` is every notice a
    start says, in their one order and through the sanitiser
    (`present::start_notices::gather`; the TUI's start and the app's). The
    keyring at boot and the notices about keys are the bundle's
    (`bundle::boot_keys`).
  - `sessions` - deleting, archiving, restoring and pinning a saved session,
    decided once for every frontend that lists them; and `panics`, the
    panics a caller catches.
- `sessions` - `capability-memory`'s file backend: each session's append-only
  log and writer lock, and the SQLite index of the logs that lists read
  (rebuilt from the logs, never the truth); no other crate uses it. The
  store (`store.rs`) saves what a `ToSave` holds; the log's writer is
  `store/log_write.rs`, the trace's `store/trace.rs`, and the index syncs in
  `store/index/sync.rs` and opens in `store/index/open.rs`.
- `poisoned-lock` - `RecoverPoisonedLock`, the one way to take a poisoned
  lock back; a leaf crate, so a crate below `session-state` names it too.
- The seven parts of `capabilities-core`, each re-exported by it whole:
  - `shell-syntax` - a `bash` line read by its words (`ShellLine`), what a
    line is to the guards and the io capability's hint
    (`classify_shell_line`), the cuts a `| head -N` made, and the lines that
    are a `read`. It reads no file.
  - `tool-types` - the built-in tools' identities and labels
    (`ToolIdentity`), the response envelope (`ToolResponse`), the traits
    `#[tool]` checks its types against (`ToolArgs`, `ToolResult`), a tool's
    progress, the golden schema snapshots, and the text helpers around what
    the model reads (plain text, code fences, turn markers, external content).
  - `session-state` - what one session keeps: its typed state store
    (`SessionState`), the live settings it chose (`LiveSetting`), its
    profile, and `RecoverPoisonedLock`, re-exported from `poisoned-lock`.
  - `workspace-files` - `workspace_fs`, the one way to walk, read and write
    the workspace without following a symlink out of it, and `attach`, which
    turns an image file into a message part.
  - `shell-jobs` - `process` (a command as its own process group, its output
    read within a bound) and `jobs` (the session's `JobBoard` of commands
    that outlive their call).
  - `context-store` - the context budget (`budget`: the `WindowPlan` and the
    shedding of old tool output), the tool results spilled to files
    (`spill`), the session memory store's contract and layout (`memory`),
    what a session did read back as a digest (`history`) and the history
    maintainer's contract.
  - `integrations` - what lulu takes in from outside: the canonical tool
    contracts (`CanonicalTool`, `WEB_SEARCH`, `ToolClaims`), MCP servers from
    the user's config and from plugins, the secrets and environment their
    processes are owed, plugin skill roots, and a skill's `SKILL.md`.
- `capabilities-core` - the contract: the `Capability` trait, its hook
  traits and `Hooks` and the values they answer with (`hooks/`), the
  resources capabilities share (`Resource`, `Provided`, and
  `CapabilityResources`, whose `get` and `with` reach every resource),
  `Slot` exclusivity, `CapabilityContext`
  and its four scopes, and the `Registry` (per agent, never global); and what
  needs the context (the plugin wire format in `plugin_wire/`, the sandbox
  settings, session rules, the paths a guard judges, the working set, the
  shell). It does not depend on `agent`. A frontend reaches a capability's own
  state through traits here, never through the capability: `Shell` (a command
  through the shell backend, gated as `bash`) and the working set (what `io`
  records, below). The canonical tool contracts (in `integrations`) are the
  one source of what the model reads of `web_search`, whoever serves it.
  Lulu ships no search of its own:
  with nothing installed the model has no `web_search`; it exists only while a
  search plugin serves it (`lulu-tavily`, `lulu-brave` or `lulu-exa`, each with a
  small server of its own and a required key;
  [plugins.md](plugins.md#canonical-tools)).
  One is added with `lulu plugin add <name>`, and its key is kept in
  the credential store (`lulu keys set "mcp:<plugin>/<server>:<VARIABLE>"`, or
  Settings; [plugins.md](plugins.md#secrets)).
- `capability-*` - the pluggable features:
  - `permission` (`Slot("approval")`, the gate authority).
  - `io` (`Slot("io")`: the local file system and shell backend, and the
    ast-grep/ripgrep `search` module). It also records, per session, the files
    its `write` and `edit` changed, with the content the session first saw
    (`changes.rs`, with what a change is compared on in `changes/content.rs`
    and where its record is saved in `changes/store.rs`;
    [sessions.md](sessions.md)), so a frontend can list, diff and revert
    them. Its `bash` runs in the OS sandbox (`sandbox.rs`, the `nono` crate on
    Unix; [sandbox.md](sandbox.md)), whose launcher is the program itself:
    `sandbox/` holds the plan (`plan.rs`), what it hides from reads
    (`read_rules.rs`) and grants beyond the sources (`granted_paths.rs`), the
    launch (`launch.rs`) and what a refusal says (`refusal.rs`).
  - `code` (a thin repo_map/ast_search surface over `io`).
  - `web-fetch`, `vision`, `skills`, `mcp`, `tool-search`. An `mcp`
    stdio server starts in the first workspace folder its capability is bound
    to (`bind_resources`), the same folder it lists as its roots; a capability
    bound to none starts it in the process's folder, and a bound folder that is
    gone fails the start with a message that says so. `McpServers`
    (`servers.rs`) keeps its connections in `servers/connections.rs` and the
    work it tracks (a refresh, a configure) in `servers/tracked_work.rs`, a
    part each; a server is connected by its transport in
    `transport/connect.rs`.
  - `skills` reads a skill (a folder holding a `SKILL.md`) from lulu's own
    folders, `<lulu home>/skills` (global, always trusted) and the workspace's
    `.lulu/skills` (project, asks before it loads until trusted), under every
    profile, `off` included; from the `skills` folder of a plugin that is on
    (global); and from the convention folders (`.claude/skills`,
    `.agents/skills`, `.codex/skills`, in the home and in the workspace) and
    the folders the user adds, each as the config switches it, a convention
    folder on by default when it is the profile's own (`off` has none). A
    global skill wins over a project one of its name, the first root wins among
    roots of one kind, lulu's roots come first in their kind, and a root holds
    at most 50 skills. A skill switched off
    (`capabilities.skills.configurations.off`, by the skill's folder, so two
    skills of one name are switched apart) is in no index and no `/name`, and
    `use_skill` refuses it by name. Lulu writes its own skill folders and never
    another agent's: `capability_skills::ops::run` is the one flow every client
    drives to create (a name the parser accepts, that the session does not
    list and no folder of its kind holds, through no link, into a folder that
    is not full; a project skill lulu wrote is pinned trusted to that content),
    remove (asked first), trust and switch, so the TUI, ACP and the app say the
    same words.
  - `compaction`.
  - `sanitizer` (tidies tool output and, last, answer prose; never file text,
    call args or code blocks).
  - `redaction` (replaces what the secrets guard of `milo-guards`
    finds, with `[redacted:<rule>]`; the table of credential shapes lives in
    the guard, not here).
  - `workspace-context`.
  - `memory` (mandatory; owns session identity, transcripts and the on-disk
    layout; recalls spills and task state per request).
  - `grounding` (keeps a weak model's claims and edits tied to what its
    tools observed: a per-turn evidence ledger, the gates on an unread or a
    test file, and the finish rules in `rules.rs` and `rules/`, each named by
    what it catches; the numbers of
    [weak-model-guards.md](weak-model-guards.md) are a column of its table
    and appear nowhere in the code).
  - `plugins` ([plugins.md](plugins.md); registered last): a plugin is an
    Agent Plugins folder of skills, MCP servers and hooks that run as commands
    outside lulu's process, with the in-tree hooks' power and never `allow`.
    It also runs the egress proxy a plugin's server can ask for. A plugin is
    found in `discovery.rs` and loaded by the failure ladder in
    `discovery/load.rs`; its hooks declaration is parsed in `hooks/parse.rs`
    and `hooks/stanzas.rs`; a hook runs in `runner.rs`, and one that outlives
    the call in `runner/async_processes.rs`; `install.rs` adds a plugin (its
    report, scaffold, removal and listing in `install/`), `check/probe.rs` is
    `lulu plugin check`, and the sheet's entries are read in
    `sheet/entries.rs`. The two Agent Plugins schemas are vendored in
    `sdk/capabilities-core/golden/agent_plugins/1.0.0/`.
    The capabilities that are only tools are not in the tree: each is a
    first-party plugin that serves its tools through an MCP server, behind
    lulu's egress proxy (browsing is `lulu-chrome` and `lulu-playwright`, web
    search is `lulu-tavily`, `lulu-brave` and `lulu-exa`, all in
    `camiloazula/lulu-coding-agents-plugins`); a capability with hooks or
    resources is in-tree. The test is what it implements (the hook traits
    its `hooks` names, the resources it offers or binds), not its name, and
    passing it is not enough on its own: `code` binds `io`'s
    code-intelligence resource, while `web-fetch` and `vision` are only tools
    and stay all the same, `web-fetch` for its URL policy and `vision` for the
    model call its tool makes.
- `cli` - the `lulu` TUI and the `lulu acp` entry point. It builds its
  `Registry` with `lulu_sdk::capabilities::registry`, in the one registration
  order every frontend shares. Its loop (`events/mod.rs`, `run_loop`) waits
  for a `Wake` (`events/wakes.rs`: keys, pastes and resizes read off the
  terminal, the loop's own channels and the agent's events, in one biased
  `select!`), runs the wake's handler, then draws; its four senders travel
  as one (`LoopSenders`, `events/senders.rs`). `App` (`app/mod.rs`) keeps
  each of its parts in the file of the part's methods: `composer.rs`,
  `config_state.rs`, `conversation.rs`, `turn_state.rs`,
  `pending_reply_state.rs` and `aside_run.rs`. `acp` is the Agent Client
  Protocol frontend for editors: `AcpState` (`state.rs`) keeps its parts the
  same way (`PromptQueue` in `prompts.rs`, `Threads` in `threads.rs`,
  `CommandList` in `commands/catalog.rs`, and the settings' four in
  `settings/`); a prompt's turn is relayed by a `TurnRelay` (`turn.rs`), a
  method per event; a command answers through `Answering`
  (`commands/answering.rs`); and `server.rs` registers a function per
  request. Both drive `agent::Agent`.
- `app` - the `lulu-app` desktop window, on GPUI through `gpui-kit` (pinned
  exactly in the workspace manifest, used by no other crate). It builds on
  `agent`, `lulu-sdk`'s registry and four capability crates (memory, mcp and
  permission, whose instances it holds, and skills, whose rows its sheet shows),
  as the TUI does, never on `cli`. What it owns is the
  window and nothing a rule decides:
  - `bridge.rs` runs agents on a tokio runtime of its own and hands calls and
    events across, in its own `channel`: what reaches the window from another
    thread wakes it on the window's thread under GPUI's test scheduler, which
    reports any other wake as not deterministic (and can deadlock on one), so
    an app test runs the window with `bridge::settle`, and clippy refuses a
    `futures` channel and a bare `run_until_parked`; `boot.rs` boots through
    the SDK as the TUI does.
  - `fleet.rs` is one `Agent` per open session, so two sessions in two
    workspaces run at once; `views/shell.rs` is the window's root (the sidebar
    and the session in front, each a `SessionView` entity), with
    `window_data/directory.rs`, `notify.rs`, `session_data/starters.rs` and
    `window_data/window_state.rs` (`app-state.json`) behind it.
  - The two views hold their state in parts: a part is a plain struct, declared
    in the file that holds its behaviour, whose fields only that file writes,
    with two exceptions. `OpenSessions.open` and `SessionLists.groups` stay
    `pub(super)`, and `Shell`'s methods in other files (`closing.rs`,
    `announce.rs`, `archiving.rs`, `rows.rs` and more) write them too. `Shell`
    holds the open sessions (`OpenSessions`, `views/shell/open.rs`), what the
    sidebar lists (`SessionLists`, `lists.rs`), the sessions that were in front,
    git's reads, the announcements, the close that waits, the project dialog,
    the rows with their selection and menus, the search, the dock, the top rows,
    what is kept between launches and the views that follow the session in
    front. `SessionView` (`views/session/mod.rs`) holds the session's conversation,
    transcript, trace, pane and composer, its tick, attention, palette and
    welcome; the trace (`TraceState`), the pane (`Pane`) and the composer have
    parts of their own. What changes one part is its method, and the handler
    that calls it, keeps and redraws is a method of the view in the part's file,
    which ties the part to the view, and a part of a part may do the same
    (sending and the queue beside the composer's `Outbox`, in
    `views/composer/outbox.rs`; the palette's flows beside `PaletteHost`, in
    `views/session/palette_host.rs`); what changes two is a flow, a method of
    the view in a file of flows (`closing.rs`, `archiving.rs`, `starting.rs`). A function
    that draws takes the view by `&` and reads it through the parts; a frame
    that must write first (the composer, the rail, the welcome, the
    transcript) makes a `Shown` that does the writes, then draws from it
    (`ComposerShown`, `RailShown`, `WelcomeShown`, `TranscriptShown`); the
    `mutable-draw` rule is a limit: no draw takes the view mutably.
  - `theme.rs` and `theme/` are the one place a colour is named and `icons.rs`
    the one place an icon is; `keymap.rs` and `keymap/` are the one table of
    keys, read by the menu bar (`menus.rs`), the palette and Help, and the one
    place a key is read by its name: a view asks the keymap's reader for its
    place (`keymap/typed.rs`) what a keystroke asks of it, and keeps its own
    checks of what is held and what has the keyboard.
  - `views/` draws: the transcript (over `agent::turn`), the composer and tray
    and their popovers, the question, shell and aside cards, the context
    meter's card, the review pane (Steps and Changes), the Settings sheet, the
    palette and Help. A view too long for one file has a folder of its parts
    beside it: `composer/` (the draw in `composer_shown.rs`, the queue in
    `outbox.rs`, the open popover in `open_popover.rs`, the popover's menu
    and where it hangs in `popover/`), `rail/` (`layout.rs` and its draw,
    `rail_shown.rs`), `empty/` (the setup row), `session/` (the commands and
    the palette's flows) and `shell/`.
  - Tests: unit tests, and the screenshot tests of `tests/screenshots/` whose
    references are `docs/design/app-screens/` ([app.md](app.md) §11).
  Its own `just` recipes (`run-app`, `bundle`) run and package it.
- `examples/http-host` - a stateless host (a turn per `POST /turn` in a fresh
  `AgentBundle::stateless_context`).
- `examples/plugins/redact-paths` - the example plugin ([plugins.md](plugins.md)).
  Its hook program, `redact-paths-hook` in `dev.lulu/hook`, depends on no
  crate of this repository, as a plugin outside it cannot; only its tests use
  lulu's crates.
- `lulu-sdk` - the one crate an agent here depends on (see
  `examples/sdk-agent`): curated `agent` re-exports, `#[tool]`, and a feature
  per capability (local ones by default). Its `boot` is what a client's start
  does before it builds an agent, in the home and file the client hands in:
  the log file and span export with the saved capture switches applied
  (`boot::services`), and the capabilities' defaults written into the user's
  config (`boot::write_capability_defaults`); the TUI's start and the app's
  call both.
- `config` - the config schema, `StorageDirs`, and the loader merging the
  home's `config.yaml` with a project's `.lulu/config.yaml`.
  `agent.max_iterations` (user config only) sets the turn's iteration limit.
  `Config` (`schema.rs`, with its accessors) keeps what a process learns
  beside the saved fields in three parts, none of them saved: the keys it
  holds and refused (`HeldKeys`, `schema/held_keys.rs`, with the methods that
  set, read and route a key), what a save is measured against (`SaveBase`,
  `schema/changed.rs`) and what the project's config set (`FromProject`).
- `secure-storage` - owner-only private files (atomic writes and appends).
- `credential-store` - OS keyring secrets, never a file.
- `keyed-http` - same-host redirects for keyed clients (the model providers).
- `tool-macro` - the `#[tool]` proc macro: the attribute read and checked
  (`ToolAttr`, `attr.rs`), the method's shape (`signature.rs`) and the
  builder written from both (`definition.rs`).
- `telemetry` - private daily logs and opt-in raw model streams, pruned after
  `logger.retention_days`, and optional OTLP -> MLflow tracing. A collector
  that refuses an export is one warning naming the endpoint and the error, not
  one error per export; exporting goes on, so spans sent after the collector
  takes them again arrive, and the batches it refused meanwhile are lost.
  Addresses in the log are `scheme://host:port/path` only, never user info or a
  query. rmcp's transport worker `ERROR` (its whole `reqwest` error) stays out
  of the log unless `logger.level` names `rmcp`; `capability-mcp` says what it
  said in its own words: one warning per server whose discovery failed, with the
  server's name and address (and, for a bare "connection closed", how to see the
  transport's reason), and one when a cached connection is found closed and a
  request connects again. What the filter hides: the worker's "join error", and
  its fatal error for a drop no request has found yet.
  A bare `debug` or `trace` holds the HTTP stack, the file walker and the OTLP
  exporter (`hyper`, `reqwest`, `ignore`, `globset`, `opentelemetry_sdk` and the
  like) at `warn`, and a level that names a target is left as written. A slot
  pick the config holds that no capability fills is warned once a process,
  however many registries find it.

## Dependencies and licences

`deny.toml` is the policy, and `cargo deny check` runs it over the whole graph,
the app's included, for each target it lists (a platform's own dependencies are
pulled in only for it). Crates come from crates.io, with no git dependency (the
guards included, below). The allow list is the permissive licences (MIT,
Apache-2.0, BSD, ISC, Zlib and the like) and MPL-2.0. There is no web view (the
app is drawn by GPUI, never a web engine) and no OpenSSL (TLS is rustls). A
yanked crate fails, and so does every RustSec advisory bar the ones `deny.toml`
ignores, each with its reason there. MPL-2.0 is allowed because its
larger-work clause lets lulu keep its own licence for a program that links an
MPL crate unmodified (the app's GPUI tree has cbindgen, a build tool, and
`option-ext`); what it asks is attribution. That is the notices files:
`THIRD-PARTY-NOTICES-lulu.md` and `THIRD-PARTY-NOTICES-lulu-app.md`, one per
shipped binary, generated by `just notices` (cargo-about, `about.toml`,
`about.hbs`) from `Cargo.lock`, and checked by `just notices-check`. The app
shows its file in Help › About.

The guards live in their own repository,
[milo-guards](https://github.com/camiloazula/milo-guards), and are
published to crates.io: each reads what an agent is about to do and says
whether it is safe or risky, and why. lulu depends on its front-door crate,
`milo-guards`, from crates.io, by version in the workspace manifest (the exact
release in `Cargo.lock`, like every other crate); `capability-permission`
judges every `bash` call with its shell guard, the address of every
`web_fetch` call (and the `url`, `uri`
and `href` arguments of an MCP tool call) with its URL guard, and the path of
every `read`, `write` and `edit` call with its file guard, and the text of every
`write` and `edit` with its secrets guard
([approvals.md](approvals.md#dangerous-commands)). The same secrets guard is
what `sdk/redaction` scrubs with. The repository holds no
lulu policy: what each mode does with a rule stays in permission. The
directories every guard reads a call against (`Paths`: the working directory,
home, the workspace folders, lulu's own folders and, on WSL, the drive mount)
are built in one place,
`capabilities_core::guard_paths`, with the one way an address is judged
(`judge_address`), so a tool that follows an address on its own (`web_fetch`
at a redirect, lulu's egress proxy for a browser plugin) judges it exactly as the
gate judges the one the model named. A change
to a guard reaches lulu by a release of the crate (a new rule is a minor
version there) and a pull request here that bumps the version, and a
rule the guard adds does not compile in `policy/bypass.rs` until that PR says
what Bypass does with it. Its crates are `MIT OR Apache-2.0` on crates.io, so
the notices list them like any other dependency, with their own (tree-sitter
and its grammars, the `url` crate and its ICU tables, `Unicode-3.0`).
tree-sitter is held at 0.26 by the guards too (their workspace manifest), so
moving it is a guard release first, then a version bump here.

## Capabilities and the SDK

- **A feature** is a `capability-*` crate implementing `Capability`, its tools
  written with `#[tool]` + `Tool::typed`, registered in
  `sdk/lulu-sdk/src/capabilities.rs`. The macro expands to `serde_json` calls
  in the crate that uses it, so that crate needs `serde_json` as a real
  dependency. An agent gets the macro's paths from
  `lulu_sdk::prelude`.
- **The SDK picks no location.** `Agent::builder()` reads no config file and
  stores only under the `StorageDirs` it is given (a default `MemoryCapability`
  follows them). `~/.lulu`, or the `--home`/`LULU_HOME` override
  (`StorageDirs::lulu_home`), is a client's choice.
- **Typed singleton resources are exclusive.** At most one loaded capability
  may offer each resource (the workspace roots, code intelligence, the history
  maintainer, session memory and the rest, listed in
  [capability-hooks.md](capability-hooks.md#resources-what-one-capability-offers-the-others));
  bundle assembly (`build_bundle` and `AgentBundle::new` alike) rejects
  ambiguous contributors. Alternative providers share a `Slot`. A slot with
  alternatives gets one command and one settings section, its providers' rows
  listed from the registry; no command names one.
- **A capability owns its config defaults** (`Capability::default_config`).
  Boot materializes the **global** doc only, and writes no project-scoped key
  back (`lulu_sdk::boot::write_capability_defaults`).
- **The structured-output path** (`Runner<D, O>`, `_return_output` and the
  repair ladder) has only tests using it today. It is foundation, not dead
  code. The run loop does not carry `O`: an `OutputSpec` holds what it needs
  of it (a structured run's finish tool and the check of an answer), the
  output travels through the loop as JSON, and the caller's event sink
  decodes it as an `O` at the edge.

## A capability crate

Every package under `capabilities/` has one layout, so a reader finds the same
thing in the same place in each:

```
capabilities/<folder>/
  src/lib.rs            a map: the crate's doc, `mod x;`, `use`,
                        `pub const ID`, `pub fn register..`
  src/capability.rs     the capability type, its constructors and inherent
                        impls (the `#[tool]` methods among them),
                        `impl Capability`, and its hook-trait impls
  src/capability/*.rs   hook-trait and resource-trait impls, when
                        capability.rs would pass 800 lines (child modules see
                        the private fields)
  src/capability/tests.rs, src/capability/tests/<topic>.rs
                        unit tests that reach capability.rs's private items
                        (a private `#[tool]` method or field)
  src/tools/<tool>.rs   a tool's code beyond its `#[tool]` method, when it
                        has any, and its argument types
  src/tests.rs, src/tests/<topic>.rs   unit tests
  tests/<topic>.rs      integration tests
```

`ID` is the name the capability registers under, what its `Capability::name`
returns; `lulu-sdk`'s list names each capability by it. The hook-trait impls
follow `impl Capability` in the order of the `Hooks` fields: turn, request,
gates, results, finish, slash, lifecycle. Where they are spread over
`capability/*.rs`, the order holds within each file.

A tool's argument types live under `src/tools/`: with the tool's code in
`tools/<tool>.rs` (code's, memory's `history_lookup.rs`, skills'
`use_skill.rs`, tool-search's, vision's), or together in `tools/args.rs`
where the tools' code is spread over several files (io's, mcp's).
A crate whose one tool has no code beyond its method keeps them in
`src/tools.rs` (web-fetch's).

No `capability.rs` passes 800 lines; plugins' is the largest, about 610, then
grounding's, about 500, and mcp's, about 480. mcp's seven `#[tool]` methods
pass their arguments to a function in `tools/<tool>.rs`, a call to a server's
tool is `invoke.rs`'s, a test, reload or disconnect of the servers is
`lifecycle.rs`'s, and the proxies of the servers' tools are built in
`dynamic_tools.rs`. What mcp's capability has published is a part of it,
`Published`, whose lookups (a server, its tools, its config) are in
`published.rs`. An inherent impl lives in the file that declares the type or
one of its parts (the `foreign-impl` limit), so the rest moves as functions
over the capability or as a part.

`clients/cli/tests/architecture.rs` checks four rules for every package
under `capabilities/`: exactly one `impl Capability` outside test code, in
`src/capability.rs`; no `#[derive(ToolArgs)]` outside `src/tools/` and
`src/tools.rs`; a `src/lib.rs` that holds nothing but docs, attributes,
`mod x;` (never an inline module), `use`, `pub const ID` and
`pub fn register` or `pub fn register_*` (`pub` alone, not `pub(crate)`);
and, for each type that implements `Capability`, the hook traits it
implements anywhere in the package, tests included, are the ones its `hooks`
names. `lulu-sdk`'s tests check that every entry of its list is named by its
crate's `ID` and builds a capability of that name.

## Types and providers

- A protocol is a `model::BackendProtocol` variant and a canonical tool a
  `capabilities_core::ToolIdentity` variant; a provider name is user data,
  which `Config::protocol_of` resolves to its protocol (only
  `ProviderName::legacy_protocol` maps `anthropic`/`openai`). A tool declares
  its display verb and target with its definition.
- Only the `anthropic` and `openai` backends exist, one per transport. Any
  server speaking either is a named provider with a `protocol` and `base_url`. Engine knowledge (`model::Engine`) lives only in
  `providers::engine`, detected from the server's answers, never from a port
  or a model name.

## Errors

A library's error is a type a caller can match, deriving `thiserror::Error`;
the rules are in [GUIDELINES.md](../../GUIDELINES.md#errors).

- **A variant is a failure a caller or a test can tell from the others.** Its
  `#[error("..")]` is lulu's sentence, and what the sentence interpolates is
  fields: `#[error("{label}: candidate tracking failed")] CandidateTracking {
  label: String }`. Two sentences that differ stay two variants.
- **Someone else's words are a field, typed where they have a type**: the
  OS's (`std::io::Error`), serde's, a URL parser's, git's stderr, an MCP
  server's or a plugin's reply. A cause the sentence already prints is a field
  named `error` with no `#[source]`, so a printer of chains does not print it
  twice; a cause passed through bare is `#[error(transparent)]`.
- **Words a `present::` function writes stay there**: the variant holds the
  typed cause and its attribute calls the function. A variant that only
  carries words is counted (`opaque-error`); each that stays says whose words
  they are (a tool's for the model, the run loop's for a tool nobody has, a
  plugin form's refusal, a person's denial, the compactor's sentence), and is
  kept by name in `ratchet::KEPT`.
- **Names**: `<Subject>Error` for a failure, `<Subject>Refusal` where lulu said
  no, `ToolFault` for a tool call lulu could not run. A crate's first type
  opens `src/error.rs`; a crate that keeps errors beside their subjects goes on.
- **A tool fails one way.** `model::ToolFault` is what `call_tool`, `ToolFn`
  and `Tool::check_args` carry, and its `Display` is what the model reads.
  `Tool::typed` and `#[tool]` take any `E: Into<ToolFault>`: a capability's own
  type with `impl From<McpError> for ToolFault` (or `ToolFault::failed`), and a
  `String` still compiles, as `ToolFault::Words`.
- **A seam between capabilities passes the supplier's error whole.** The seam's
  crate cannot name the supplier's enum, so its error is that error boxed,
  never its words: `CodeIntelligence` returns `ToolFault`, and
  `integrations::SpawnError` is a `Box<dyn Error + Send + Sync>`.
- **A `String` is fine once the error has become words on their way to a
  reader**, as a value and never the `E` of a `Result`: a view's or an event's
  field (`AsideStatus::Failed`), what a model or an editor reads
  (`ToolResponse.error`, an ACP error's message), a log field. The turn from
  type to words is `error.to_string()` there, once; a client keeps the typed
  error until it draws or sends (the cli's `PendingReplyPayload`, the app's
  `Landed`). Each client asks its agent through one small type: acp's and the
  app's `AskError`, the cli's `ReplyLost`.
- **`anyhow` is for a program's edge**: `main`, start-up, a command that
  prints and ends, in `clients/` and `examples/` only
  (`clients/cli/tests/architecture/program_edge.rs`). A typed error enters it
  by its `Display` (`anyhow!("{error}")`), so no chain is added to what
  `{:#}` prints. `telemetry` and `lulu-sdk` return `TelemetryError` and
  `BootError`.

## Redaction and file traversal

- **Redaction** is `sdk/redaction`, which scrubs each assembled request at the
  serialization boundary, not in a `before_request` hook; `agent` ->
  `redaction` is deliberate. `capability-redaction` is only config
  and `after_tool`. What is a secret is the guard's to say: `sdk/redaction`
  keeps no table of shapes of its own and replaces each span of
  `milo_guards::secrets::find_spans` (and, when switched on, of
  `find_high_entropy`) with `[redacted:<rule>]`, where the rule is the guard's
  wire name. It adds three things of its own, each with rows in its suite: the
  phone switch (the guard always finds a number); `stays_readable`, the
  exemptions the scrub has always made (the password of an address on a
  reserved host, a whole Stripe `sk_test_` key, a `your-…` stand-in), each
  applied only when the whole span is that one thing; and the supplements
  (`sdk/redaction/src/supplements.rs`), shapes wider than the guard on purpose
  (any `sk-` key of 20 or more characters with a digit, an unquoted `NAME: value`
  under an UPPER_SNAKE secret name, as env and compose files write it) because a
  scrub may over-redact where the gate must not over-ask. The supplements never
  feed the gate, which reads the guard alone. The trade-off: a lowercase or
  camelCase `name: value` with no digit (`password: correcthorsebattery`) is not
  scrubbed, since code in Ruby, Swift, Dart and Elixir ends lines with
  `password: password`. The gate reads the same table for what
  a `write` puts in a file ([approvals](approvals.md#secrets-in-what-a-write-puts-in-a-file)).
- **File traversal** is `capabilities_core::workspace_fs`. The
  walker never enters a linked worktree of the repository the walk is in below
  its root (another checkout of the same files, so every match would show
  twice). A folder counts as one only when git's own record agrees: its `.git`
  file names `<common git dir>/worktrees/<name>` and that folder's `gitdir`
  names the `.git` file back, so a copied or hand-moved checkout is walked,
  and so is a worktree of another repository; the pointer is compared as git
  wrote it, so a worktree whose path changed under it after it was added (an
  ancestor folder later replaced by a link, a rename that differs only in
  case) is walked until `git worktree repair` rewrites the pointer. A walk
  outside a working tree (no repository, or a bare one, whether `.git` is the
  bare folder or a file naming one) hides nothing. A one-level listing sets
  `enter_worktrees` to name the folder anyway. The ignore files that filter a
  walk (`.gitignore`, `.ignore`, `.git/info/exclude`) are the root's own and
  those below it, plus, when the root is a folder inside a git working tree,
  the folders between it and the top of that tree (the nearest `.git`, a
  folder or the file of a linked worktree), where git's own rules stop. None
  above the top applies, and with no repository none above the root does, so a
  session's worktree at `<repo>/.lulu/worktrees/<name>` is not emptied by
  `.lulu/.gitignore` (`*`), nor a workspace under `~` by a dotfiles
  `~/.gitignore` (unless `~` is itself a working tree, with a `~/.git`: then
  git's own rules apply, and hide what git would). A folder in no repository
  still honours its own `.gitignore`. The user's global ignore file applies as
  the `ignore` crate reads it. In a subfolder of a working tree the crate also
  applies `.ignore` files above the top, and a nested repository there is cut
  off from the outer `.gitignore`. A linked worktree's `<common>/info/exclude`
  applies from a subfolder of the worktree but not at its root.
  `workspace_fs::nested_worktrees(root)` names the folders that walk hides
  (at most 512 of them; the repository's own record of its worktrees, below `root`, the outermost
  only; no process, no folder name), which is what a tool that cannot use the
  walker says instead ([weak-model guards](weak-model-guards.md#other-checkouts-of-the-repository-are-left-out)).
