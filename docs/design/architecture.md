# Architecture: layers and crates

How the workspace is laid out and what each crate owns. `GUIDELINES.md` has
the one-line rules; this page is the mechanics behind them.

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
- The gates build and test the app with everything else (see "Gates and the
  app" below): only `lulu-app` reaches GPUI, and clippy and coverage leave
  no package out.

The seam to understand first is **agent -> capabilities**.

## The crates

- `model` - the provider-agnostic abstraction (`Model` trait,
  `Message`/`Part`/`Tool`, streaming). No vendor code.
- `providers` - the **`anthropic`** and **`openai`** HTTP backends, serving any
  number of named providers. `InstrumentedModel` adds telemetry at resolve
  time. Decoders log every stream piece they skip.
- `agent` - the agent, in four layers, outermost first:
  - `session.rs` - the session layer and the type frontends talk to.
    `agent::Agent` takes `AgentOp`s in and emits `AgentEvent`s out: the op
    queue in front of one bundle (cancel, inline approvals, model switching,
    shutdown). It holds no session and no conversation: every op that touches
    a conversation names it by session id, and the bundle derives that
    session's capability context from the id (`AgentBundle::session_context`)
    and loads and saves its transcript.
  - `conversation.rs` - the bundle's conversation layer: it loads a session's
    transcript, runs a turn over it (`AgentBundle::run_turn`), records the
    durable pair (`record_turn`, `save_turn`), measures the context gauge, and
    prepares compaction passes.
  - `bundle.rs` - assembles the runner and the capabilities into an
    `AgentBundle`.
  - `runtime.rs` - the run loop: `Runner`/`RunnerBuilder` plus `run_loop` (turn
    loop, tool dispatch, structured-output repair), streaming `RunEvent`s.
    `Runner::resume` continues a deferred run.

  Beside the layers sit the operations every frontend shares, with no screen
  in them, so the terminal and the app consume one copy (a client keeps how a
  thing looks and which key reaches it, and nothing else;
  [frontends.md](frontends.md)):
  - `turn` - the turn reducer, `Transcript`: `AgentEvent`s in, blocks and
    turns out, with the diff model (`turn::diff`) and the detail view's
    behaviour (`turn::detail`, with `turn::job`, which ties a `wait` or a `stop` to the
    job it is about). The one place a turn's rules live.
  - `typed` and `paste` - which characters of a line are a command, a path, an
    image chip or a held paste, and what a long paste becomes when sent;
    `field` - a one-line field with a caret (a sheet's filter, a field being
    edited, the detail view's search) and what each typing key does to it;
    `file_picker` - the `@` picker's files, rows, mention and what a choice writes;
    `choices` - the effort groups and their locked rows.
  - `question`, `shell`, `aside` and `ladder` - an approval's choices and what
    a deny settles; a `!cmd` run and what saving it sends; the side question
    and its card; the order `esc` takes.
  - `project` - which project a folder is (`Project::find`: by its primary
    folder or a worktree of it, else the folder alone), the folders a session
    in it works in (`Project::sources`), the entries of the user's `projects:`
    it skips and why, and the edits the app's dialog makes;
    [projects.md](projects.md).
  - `config_writer` - the serialized writer of the user's `config.yaml` and
    `apply_config_change` (clone, save, swap). It picks no location: the
    client passes the path.
  - `provider_ops` - create, rename, re-point and delete a provider, save its
    key (a `KeyJob` runs the keyring off the event loop, with its undo), the
    address-bound key rule, and the connection test. Each answers with an
    `Effect` the frontend carries out. `provider_form` is the form's fields
    and words (`Form`), the model both clients drive.
  - `model_ops` - the live model list of each provider and the sampling
    settings of the model in use.
  - `boot_keys` - the keyring at boot and the notices about keys.
  - `capability_rows`, `mcp_config` and `settings_fields` - the rows of the
    capabilities, MCP and logging settings, shared by the TUI's sheets
    and the app's Settings sheet.
  - `commands::plan` - what a typed `/effort`, `/thinking`, `/profile` or
    `/resume` asks (`/mode` needs the permission capability, which the SDK
    does not use); `commands::fuzzy` - the palette's matching.
  - `present` and `text` - every sentence a client says, and the width and
    label helpers they share.
- `sessions` - `capability-memory`'s file backend: each session's append-only
  log and writer lock, and the SQLite index of the logs that lists read
  (rebuilt from the logs, never the truth); nothing else may use it.
- `capabilities-core` - the `Capability` trait, lifecycle hooks, `Slot`
  exclusivity, `CapabilityContext`, `LiveSetting`, and the `Registry` (per
  agent, never global). It must not depend on `agent`. A frontend reaches a
  capability's own state through traits here, never through the capability:
  `Shell` (a command through the shell backend, gated as `bash`) and the
  working set (what `io` records, below). It also holds the canonical tool
  contracts (`CanonicalTool`, `WEB_SEARCH`): the one source of what the model
  reads of `web_search`, whoever serves it. Lulu ships no search of its own:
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
    (`changes.rs`; [sessions.md](sessions.md)), so a frontend can list, diff and
    revert them. Its `bash` runs in the OS sandbox (`sandbox.rs`, the `nono`
    crate on Unix; [sandbox.md](sandbox.md)), whose launcher is the program
    itself.
  - `code` (a thin repo_map/ast_search surface over `io`).
  - `web-fetch`, `vision`, `skills`, `mcp`, `tool-search`. An `mcp`
    stdio server starts in the first workspace folder its capability is bound
    to (`bind_resources`), the same folder it lists as its roots; a capability
    bound to none starts it in the process's folder, and a bound folder that is
    gone fails the start with a message that says so.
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
  - `grounding`.
  - `plugins` ([plugins.md](plugins.md); registered last): a plugin is an
    Agent Plugins folder of skills, MCP servers and hooks that run as commands
    outside lulu's process, with the in-tree hooks' power and never `allow`.
    It also runs the egress proxy a plugin's server can ask for. The two Agent
    Plugins schemas are vendored in
    `sdk/capabilities-core/golden/agent_plugins/1.0.0/`.
    The rule for what leaves the tree: a capability that is only tools becomes a
    first-party plugin serving it through an MCP server, behind lulu's egress proxy
    (browsing is `lulu-chrome` and `lulu-playwright`, web search is
    `lulu-tavily`, `lulu-brave` and `lulu-exa`, all in
    `camiloazula/lulu-coding-agents-plugins`); a capability with hooks or
    resources stays in-tree. The test is the `Capability` methods it overrides,
    not its name, and passing it is not enough on its own: `code` binds `io`'s
    code-intelligence resource, while `web-fetch` and `vision` are only tools
    and stay all the same, `web-fetch` for its URL policy and `vision` for the
    model call its tool makes.
- `cli` - the `lulu` TUI and the `lulu acp` entry point. It builds its
  `Registry` with `lulu_sdk::capabilities::registry`, in the one registration
  order every frontend shares. `acp` is the Agent Client Protocol frontend
  for editors. Both drive `agent::Agent`.
- `app` - the `lulu-app` desktop window, on GPUI through `gpui-kit` (pinned
  exactly in the workspace manifest, used by no other crate). It builds on
  `agent`, `lulu-sdk`'s registry and the four capability crates whose
  instances it holds, as the TUI does, never on `cli`. What it owns is the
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
    and the session in front, each a `Workspace` entity), with `directory.rs`,
    `notify.rs`, `starters.rs` and `window_state.rs` (`app-state.json`) behind it.
  - `theme.rs` and `theme/` are the one place a colour is named and `icons.rs`
    the one place an icon is; `keymap.rs` is the one table of keys, read by the menu bar
    (`menus.rs`), the palette and Help.
  - `views/` draws: the transcript (over `agent::turn`), the composer and tray
    and their popovers, the question, shell and aside cards, the context
    meter's card, the review pane (Steps and Changes), the Settings sheet, the
    palette and Help.
  - Tests: unit tests, and the screenshot tests of `tests/screenshots/` whose
    references are `docs/design/app-screens/` ([app.md](app.md) §11).
  Its own `just` recipes (`run-app`, `bundle`) run and package it; the gates
  build and test it with the rest of the workspace.
- `examples/http-host` - a stateless host (a turn per `POST /turn` in a fresh
  `AgentBundle::stateless_context`).
- `examples/plugins/redact-paths` - the example plugin ([plugins.md](plugins.md)).
  Its hook program, `redact-paths-hook` in `dev.lulu/hook`, depends on no
  crate of this repository, as a plugin outside it cannot; only its tests use
  lulu's crates.
- `lulu-sdk` - the one crate an agent here depends on (see
  `examples/sdk-agent`): curated `agent` re-exports, `#[tool]`, and a feature
  per capability (local ones by default).
- `config` - the config schema, `StorageDirs`, and the loader merging the
  home's `config.yaml` with a project's `.lulu/config.yaml`.
  `agent.max_iterations` (user config only) sets the turn's step limit.
- `secure-storage` - owner-only private files (atomic writes and appends).
- `credential-store` - OS keyring secrets, never a file.
- `keyed-http` - same-host redirects for keyed clients (the model providers).
- `tool-macro` - the `#[tool]` proc macro.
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

## Gates and the app

`just verify` is the one gate, and it builds the whole workspace, the app
included, with the one Rust `rust-toolchain.toml` pins (also `rust-version`,
the minimum supported version, and CI's): clippy's check pass and one
instrumented build every test runs from, then the dependency gates and the
notices. GPUI stays inside the app: `clients/cli/tests/architecture.rs` fails
when any other member reaches a GPUI crate in the resolved graph, when
`verify` does not run every gate or clippy or coverage leaves a package out,
when a recipe picks another compiler, and when the pinned Rust,
`rust-version` and CI's disagree. [CONTRIBUTING.md](../../CONTRIBUTING.md)
lists the gates.

## Dependencies and licences

`deny.toml` is the policy, and `just deny` enforces it over the whole graph,
the app's included: crates come from crates.io only, with no git
dependency (the guards included, below); the licence must be on the
allow list in `deny.toml` (permissive ones such as MIT, Apache-2.0, BSD, ISC and
Zlib, and MPL-2.0); no GPL, AGPL, LGPL or source-available licence; no web view (the app is drawn by GPUI,
never a web engine) and no OpenSSL; every RustSec advisory fails, bar the ones
`deny.toml` ignores, each with a reason and a re-check date or the event that
reopens it (the three zbus notices: 2026-12-20, or a release of the keyring store on
`secret-service` 6). MPL-2.0 is allowed
because its larger-work clause lets lulu keep its own licence for a program that
links an MPL crate unmodified (the app's GPUI tree has cbindgen, a build tool,
and `option-ext`); what it asks is attribution. That is the notices files:
`THIRD-PARTY-NOTICES-lulu.md` and `THIRD-PARTY-NOTICES-lulu-app.md`, one per
shipped binary, generated by `just notices` (cargo-about, `about.toml`,
`about.hbs`) from `Cargo.lock`, and checked by `just notices-check`. A change to
`Cargo.lock` that adds, removes or bumps a crate runs `just notices` in the same
PR. The app shows its file in Help › About.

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
home, the workspace folders and lulu's own folders) are built in one place,
`capabilities_core::guard_paths`, with the one way an address is judged
(`judge_address`), so a tool that follows an address on its own (`web_fetch`
at a redirect, lulu's egress proxy for a browser plugin) judges it exactly as the
gate judges the one the model named. A change
to a guard reaches lulu by a release of the crate (a new rule is a minor
version there) and a pull request here that bumps the version, and a
rule the guard adds does not compile in `policy.rs` until that PR says what
Bypass does with it. To try a guard checkout before it is released, point
cargo at it for one command, with the path to your checkout (absolute, or
relative to the directory you run in):
`cargo test --config 'patch.crates-io.milo-guards.path="/path/to/milo-guards/crates/guards"'`.
It rewrites `Cargo.lock` (the guards lose their registry source), so run
`git checkout Cargo.lock` before the gates, which are `--locked`.
Its crates are `MIT OR Apache-2.0` on crates.io, so the notices list them
like any other dependency, with their own (tree-sitter and its grammars, the
`url` crate and its ICU tables, `Unicode-3.0`). tree-sitter is
held at 0.26 by the guards too (their workspace manifest), so moving it is a
guard release first, then a version bump here.

## Rules that shape the layout

- **Add features as capabilities, not as agent edits.** A feature is a
  `capability-*` crate implementing `Capability`, its tools written with
  `#[tool]` + `Tool::typed`, registered in `sdk/lulu-sdk/src/capabilities.rs`.
- **The SDK picks no location.** `Agent::builder()` reads no config file and
  stores only under the `StorageDirs` it is given (a default `MemoryCapability`
  follows them). `~/.lulu`, or the `--home`/`LULU_HOME` override
  (`StorageDirs::lulu_home`), is a client's choice.
- **`#[tool]` crates need `serde_json` as a real dependency**, never a
  dev-dependency, whatever `machete` says. An agent gets the macro's paths from
  `lulu_sdk::prelude`.
- **Typed singleton resources are exclusive.** At most one loaded capability
  may contribute workspace roots, code intelligence, a history maintainer, or
  session memory. Put alternative providers in the same `Slot`; bundle assembly
  rejects ambiguous contributors. A slot with alternatives gets one command and
  one settings section, its providers' rows listed from the registry; no
  command names one.
- **Capabilities own their config defaults** (`Capability::default_config`).
  Boot materializes the **global** doc only; never write project-scoped keys
  back.
- **The structured-output path is foundation, not dead code.** `Runner<D, O>`,
  `_return_output` and the repair ladder have only tests using them today; keep
  them.
- **Decompose by responsibility, not line count.** The smell is a giant
  *method*; about 500 production lines is a soft review trigger.

## Types and providers

- **An enum is the single source of truth for its variants.** No parallel
  `const` arrays of an enum's values: make the enum authoritative (`ALL`,
  `as_str`) and key tables by the variant, not by magic strings.
- **Protocol and tool identity variants are canonical; a provider name is user
  data.** Key logic on `model::BackendProtocol` and
  `capabilities_core::ToolIdentity` variants, never on raw strings or a
  provider name (use `Config::protocol_of`; only
  `ProviderName::legacy_protocol` maps `anthropic`/`openai`). A tool declares
  its display verb and target with its definition.
- **Two transports, any number of named providers.** Only the `anthropic` and
  `openai` backends exist (add one for a new transport only). Any server
  speaking either is a named provider with a `protocol` and `base_url`. Engine
  knowledge (`model::Engine`) lives only in `providers::engine`, detected from
  the server's answers, never from a port or a model name.
- **tokio features are enumerated, not `full`.** Add a new module's feature to
  `[workspace.dependencies].tokio`.
- **`dbg!`, `unimplemented!` and `mem::forget` are `deny`.**
  `unwrap`/`expect`/`panic` are `warn` in production (idiomatic in tests).
  Prefer `Result` and `?`; gate a deliberate panic behind
  `#[allow(clippy::expect_used, reason = "...")]`.
- **Do not re-enable the disabled clippy lints.** The per-lint opt-outs in
  `Cargo.toml` (such as `too_many_lines`) are deliberate; change one only with
  a reason.
- **No `unsafe`.** `unsafe_code = "forbid"` workspace-wide.

## Redaction and file traversal

- **Redaction is mandatory and final.** `sdk/redaction` scrubs each assembled
  request at the serialization boundary, not in a `before_request` hook;
  `agent` -> `redaction` is deliberate. `capability-redaction` is only config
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
- **All workspace file traversal goes through
  `capabilities_core::workspace_fs`.** Never hand-roll symlink handling. The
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
