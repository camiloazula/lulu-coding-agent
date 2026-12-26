# Architecture

How the code is laid out and why, for a contributor. The rules are in
[GUIDELINES.md](../GUIDELINES.md); how to build, test and submit is in
[CONTRIBUTING.md](../CONTRIBUTING.md). Each area below says what you must know
before you change it. The detail is in the code.

- [The layers](#the-layers)
- [The crates](#the-crates)
- [Capabilities and the SDK](#capabilities-and-the-sdk)
- [A capability crate](#a-capability-crate)
- [Capability hooks](#capability-hooks)
- [Frontends](#frontends)
- [Sessions](#sessions)
- [Approvals](#approvals)
- [The sandbox](#the-sandbox)
- [Windows](#windows)
- [Projects](#projects)
- [The system prompt](#the-system-prompt)
- [Tool metadata](#tool-metadata)
- [Weak-model guards](#weak-model-guards)
- [Types and providers](#types-and-providers)
- [Errors](#errors)
- [Redaction and file traversal](#redaction-and-file-traversal)
- [Dependencies and licences](#dependencies-and-licences)

## The layers

The Cargo workspace has three folders, and `examples/`:

- `clients/` holds the frontends: `cli` (the `lulu` terminal UI, one-shot mode
  and `lulu acp`), `acp` (the Agent Client Protocol server for editors) and
  `app` (the desktop app).
- `sdk/` holds what a client builds on: the model interface, the providers, the
  agent and its contracts.
- `capabilities/` holds the features. A capability's folder drops the
  `capability-` prefix of its crate name.

`clients/cli/tests/architecture.rs` enforces the arrows:

- A client uses only `agent` and `lulu-sdk` from `sdk/`, and may use
  `capabilities/` for the instances it holds itself.
- `sdk/` uses only `sdk/`, except `lulu-sdk`.
- Capabilities never use `agent` or `providers`, and never each other: they
  share through [resources](#capability-hooks).
- Only `lulu` uses a client (`acp`); the app uses none.
- Nothing in `sdk/` implements `Capability`.
- Only `lulu-app` reaches a GPUI crate.

The seam to understand first is **agent → capabilities**.

`capabilities-core` is built on seven crates and re-exports each whole, so a
caller has one import path. Their own arrows are in
`clients/cli/tests/architecture/core_parts.rs`.

## The crates

| Crate (`sdk/`) | Owns |
| --- | --- |
| `model` | The provider-agnostic interface: `Model`, messages, tools, streaming, approvals. No vendor code. |
| `providers` | The `anthropic` and `openai` HTTP backends, and all knowledge of engines. |
| `agent` | The agent: the op loop, a session's turns, the bundle, the run loop, and what every frontend shares. |
| `capabilities-core` | The `Capability` contract, hook traits, shared resources, `Registry`, the plugin wire format. |
| `shell-syntax` | A `bash` line read by its words. |
| `tool-types` | Built-in tool identities, the result envelope, what `#[tool]` checks. |
| `session-state` | One session's typed state, live settings and profile. |
| `workspace-files` | `workspace_fs`, the one way to walk, read and write the workspace. |
| `shell-jobs` | The shell that runs a command, a command's processes (a process group; on Windows a job object), and a session's background jobs. |
| `context-store` | The context budget (`WindowPlan`), spilled tool output, the session memory contract. |
| `integrations` | What comes from outside: canonical tool contracts, MCP server configs, secrets, `SKILL.md`. |
| `sessions` | Memory's file store: each session's log, lock and index. |
| `redaction` | Scrubs each request at the serialization boundary. |
| `config` | The config schema, the loader and `StorageDirs`. |
| `lulu-sdk` | The one crate an agent of your own depends on: re-exports, `#[tool]`, a feature per capability. |
| `tool-macro` | The `#[tool]` macro. |
| `secure-storage`, `credential-store` | Owner-only private files; OS keyring secrets. |
| `keyed-http` | Same-host redirects for keyed clients. |
| `telemetry` | Local logs, opt-in raw streams, optional OTLP export. |
| `poisoned-lock` | The one way to take a poisoned lock back. |

| Capability (`capabilities/`) | Provides |
| --- | --- |
| `permission` | The gate on every writable call (`Slot("approval")`). |
| `io` | Files, search and the shell with its sandbox (`Slot("io")`); what `write` and `edit` changed. |
| `code` | A repository map and syntax-tree search over `io`. |
| `memory` | Sessions and transcripts. Mandatory. |
| `compaction` | Summarises old turns. |
| `grounding` | Keeps a weak model's claims and edits tied to what its tools showed. |
| `sanitizer`, `redaction` | Tidy tool output and answers; scrub secrets. |
| `workspace-context` | The workspace facts and project guides in the prompt. |
| `skills`, `mcp`, `tool-search`, `vision`, `web-fetch` | Skills, MCP servers, finding deferred tools, image description, fetching a page. |
| `plugins` | Loads plugins and runs their hooks. Registered last. |

`agent` has four layers, outermost first: `op_loop.rs` (`Agent`: `AgentOp`s in,
`AgentEvent`s out, one at a time), `conversation.rs` (loads a session's
transcript, runs a turn, records it), `bundle.rs` (the runner and its
capabilities) and `run.rs` (one run of the model through tools). Beside them,
`turn/`, `input/`, `commands/`, `settings/`, `present/` and `sessions` hold
what every frontend shares.

A client draws and binds keys. The TUI (`clients/cli`) keeps `App`'s parts in
`app/`, its sheets in `panels/`. The app (`clients/app`) runs agents on its own
tokio runtime (`bridge.rs`), one per open session (`fleet.rs`), draws in
`views/`, names colours only in `theme`, and keys only in `keymap`.

A capability with hooks or resources stays in the tree. One that is only tools
may leave as a plugin that serves them through an MCP server behind lulu's
egress proxy, as browsing and web search have
([plugins.md](plugins.md#first-party-plugins)). `web-fetch` and `vision` are
only tools and stay, for the URL policy lulu enforces and the model call it
makes.

`examples/` holds an agent on the SDK (`sdk-agent`), a stateless HTTP host
(`http-host`) and an example plugin ([plugins.md](plugins.md#the-example)).

The guards that judge commands, paths, addresses and secrets are the
[milo-guards](https://github.com/camiloazula/milo-guards) crate, from
crates.io. It holds no lulu policy: what each mode does with a finding stays in
`capability-permission`. A new guard rule does not compile in
`policy/bypass.rs` until you say what `bypass` does with it. tree-sitter is held
at the version the guards use.

## Capabilities and the SDK

- **A feature** is a `capability-*` crate implementing `Capability`, its tools
  written with `#[tool]` and `Tool::typed`, registered in
  `sdk/lulu-sdk/src/capabilities.rs`. The macro expands to `serde_json` calls,
  so the crate needs `serde_json` as a real dependency.
- **The SDK picks no location.** `Agent::builder()` reads no config file and
  stores only under the `StorageDirs` it is given. `~/.lulu` and `--home` are a
  client's choice.
- **Singleton resources are exclusive.** At most one loaded capability may offer
  each. Bundle assembly refuses a second. Alternative providers share a `Slot`;
  a slot with alternatives gets one command and one settings section.
- **A capability owns its config defaults** (`Capability::default_config`). Boot
  writes the global file only, never a project-scoped key back.
- **The structured-output path** (`Runner<D, O>`, `_return_output`, the repair
  ladder) is part of the SDK, though only tests use it today.

## A capability crate

Every package under `capabilities/` has one layout:

```
capabilities/<folder>/
  src/lib.rs            a map: the crate's doc, `mod x;`, `use`,
                        `pub const ID`, `pub fn register..`
  src/capability.rs     the type, its constructors and `#[tool]` methods,
                        `impl Capability` and its hook-trait impls
  src/capability/*.rs   hook and resource impls, when capability.rs
                        would pass 800 lines
  src/tools/<tool>.rs   a tool's code and argument types
                        (or src/tools.rs, for one small tool)
  src/tests.rs          unit tests
  tests/<topic>.rs      integration tests
```

`ID` is the name the capability registers under. Hook-trait impls follow
`impl Capability` in the order of the `Hooks` fields.
`clients/cli/tests/architecture.rs` checks the layout: one `impl Capability`, in
`src/capability.rs`; no `#[derive(ToolArgs)]` outside `src/tools`; a `lib.rs`
with no logic; and every hook trait a type implements named in its `hooks`.

## Capability hooks

The hooks are seven traits: `TurnHooks`, `RequestHooks`, `ToolGates`,
`ToolResultHooks`, `FinishHooks`, `SlashCommands` and `Lifecycle`. A capability
implements what it needs and names each in `Capability::hooks`. A trait it does
not name is never asked.

**Order belongs to the dispatcher** (`agent::CapabilitySet`). The table on
`Hooks`
([`hook_traits.rs`](../sdk/capabilities-core/src/hooks/hook_traits.rs)) is the
authority on order, how answers combine and what a panic counts as. Tests pin
it. Never loop over capabilities yourself.

- Registration order, in `sdk/lulu-sdk/src/capabilities.rs`, decides the
  pipelines. Tests pin what depends on it: sanitizer, then redaction, then
  grounding for `after_tool`, and `plugins` last. Pin any new dependency.
- Gates run in three phases: `before_tool` (pure: no prompts, no network),
  `before_tool_interactive` (the user is asked), `before_tool_egress` (network
  checks). If a gate rewrites the arguments, the whole `before_tool` phase runs
  again on the new ones.
- A panicking gate denies.

**State** that belongs to a session lives in `SessionState`, never in a process
static. A process shared by sessions stays in the capability, and each
session's hold on it in its state.

**Lifecycle.** `configure` is synchronous and never waits on the network or a
process; it may schedule background discovery, and `tools_generation` says when
the tools changed. `reset_session` and `shutdown` are async and bounded by a
deadline.

**Resources** are how capabilities share: one offers a handle (`provide`), the
others take it (`bind_resources`) by its trait, never by the other's crate.

## Frontends

The TUI, ACP, one-shot mode and the app feed the same `AgentEvent`s to one
reducer, `agent::turn::Transcript` (`sdk/agent/src/turn`), and draw or send what
it holds. A turn's rules live there once: what is an answer, how a rejected
draft or an unfinished turn shows, how steps settle, what folds, and the trace.
A block has no colour, glyph, width or key; its words come from
`agent::present`.

**A change to a turn's rules is one pull request in the reducer, with its test
there, plus a drawing test per client.** Client tests are about drawing and wire
format and re-test no rule. ACP and one-shot cannot take text back, so they hold
the answer until its segment ends.

What two frontends would each write also lives in `sdk/agent`: typed text and
pickers (`input/`), slash commands, `!cmd` and the side question (`commands/`),
provider, key and settings operations (`settings/`), approval choices and the
`esc` ladder. An operation answers with an `Effect` the client carries out.

Harnesses to extend before you mock a neighbour:

| What | Where |
| --- | --- |
| The reducer: events in, blocks out | `sdk/agent/src/turn/tests` |
| ACP over the wire, against a `FakeAgent` that plays the `Script` each test declares | `clients/acp/src/protocol_tests.rs` |
| `lulu acp` end to end, against a loopback fake model | `clients/cli/tests/acp_stdio.rs` |
| TUI rows and golden screens | `clients/cli/src/panels/render_tests.rs` |
| The app's boards and flows | `clients/app/tests/screenshots/` |

A test that runs the app's window waits with `bridge::settle`, and whatever
reaches the window from another thread crosses in `bridge::channel`. GPUI's test
scheduler reports any other wake as not deterministic and can deadlock on it, so
clippy refuses a `futures` channel and a bare `run_until_parked`. A long
scenario is a fixture type with a method for each part (`TwoWorkspaces`,
`ProjectWorkspace`).

## Sessions

The **memory capability owns sessions**: ids, transcripts and every path, through
`capabilities_core::SessionMemory` and its `SessionLayout`. Never build a session
path by hand. A frontend names the session on every op; nothing keeps a "current"
one.

A session is two places:

- The home store, `~/.lulu/sessions`: an append-only log `<id>.jsonl` (one JSON
  record a line, never changed in place; rewritten compactly only when it has
  grown large), its writer lock and trace, and `index.sqlite`, an index that is
  rebuilt from the logs and never the truth. One process writes a session.
- The workspace's `.lulu/sessions/<id>/`: spilled output, artifacts, the events
  journal, the changes record and images. The session's tools can write there,
  so a frontend never draws what a turn did from it.

**The agent only appends to turn history.** Compaction rewrites memory's store;
the session layer only drives it.

**Budgets come from `WindowPlan`**
([`budget.rs`](../sdk/context-store/src/budget.rs)): how a window splits between
prompt and reply, and when old tool output is shed or history compacted. Add no
free-standing fraction.

## Approvals

Every writable tool call goes through one gate, `capability-permission`. What
each mode asks about, runs or refuses is its `policy` module; the promise to the
user is in [SECURITY.md](../SECURITY.md#what-counts). A tool declares which
arguments a guard reads (`guards(..)` on `#[tool]`); an MCP tool's are found by
name.

A question is decided by one of two routes:

- **Inline.** The session layer installs an `ApprovalProvider` that asks while
  the run waits. An "allow for the session" keeps a `SessionRule` in
  `SessionState`, never saved. A risky call has none.
- **As data.** With no provider the run ends deferred, listing the calls with
  their findings. The caller resumes with a decision for each. Edited arguments
  are judged again.

**Fail-safe, never fail-open.** With no approval channel a writable call does not
run; a panicking gate denies; a command the sandbox cannot confine does not run.
A frontend's own shell run (`AgentOp::RunShell`) goes through the same gate. The
user's `!cmd` is ungated; do not gate it.

## Installing and trusting a plugin

Both are two steps in `capability-plugins`, so that no client can act on what
nobody was shown.

- `install::prepare` fetches and reads a plugin and returns a `Prepared`, which
  holds the copy. `Prepared::apply` takes a `Consent`, and only the plan it
  came with makes one. Dropping a `Prepared` removes the copy, so a client
  drops it whenever its question goes away.
- `ops::run` answers a trust with a `TrustAsk`: what would be pinned, and the
  question. Only `TrustAsk::confirm` pins.

A new way to install or trust goes through these, and shows the plan's lines
and question, or the ask's, before it answers. What lulu remembers of a plugin
is in the user's home, never in the plugin's folder, so a repository cannot
ship it. A plugin's own text reaches a person only through the one rule in
`install/parts_listing.rs`.

An install stages in the home, not in a plugin root (`install/staging.rs`): a
project's root is in the user's repository. It copies into the root only to
rename the folder into place. A staging folder is locked while its install
lives, and the next install sweeps the ones nothing holds.

## The sandbox

lulu never sandboxes its own process. A sandboxed command is lulu's own program
started again in launcher mode, which applies a plan (folders to read and write,
network, processes) through the `nono` crate and then `exec`s the shell
(`capabilities/io/src/sandbox.rs`). So **every program built on the SDK calls
`capability_io::sandbox::enter()` first in `main`**; a program that does not has
no launcher, and its commands are refused. A sandbox that cannot be applied runs
nothing. Plugins' hooks and servers start through the same launcher.

A test binary cannot be a launcher: it builds `LocalIo::without_sandbox()` or
`PluginsCapability::without_sandbox()`. The real sandbox tests are
`capabilities/io/tests/sandbox.rs`. `just no-sandbox` builds the path of a
platform with no sandbox (Windows) with `--cfg lulu_no_sandbox`, to run it on a
Mac or Linux.

What a command may touch and what is not stopped:
[SECURITY.md](../SECURITY.md#what-the-sandbox-does-not-stop). The settings:
[configuration.md](configuration.md#the-sandbox).

## Windows

lulu runs on Windows with no OS sandbox
([SECURITY.md](../SECURITY.md#windows) says what that leaves open), and its
tests run there. Keep these when you change code:

- **One shell**, Git Bash, found by `shell_jobs::shell_program`. The io
  capability runs a line with it and the gate reads the line with its grammar
  (`guard_paths::line_shell`); a bare `bash` is never started.
- **A command's processes are a job object** (`shell_jobs::process`): the child
  starts suspended and joins the job before it runs, so nothing it starts is
  outside. Start a command with `spawn_grouped`. An MCP stdio server is one too, through
  the wrapper `rmcp` spawns it with.
- **A program a user named** is looked for with `program_to_start`, since
  `Command` does not find `npx.cmd`; a child gets no console window
  (`no_window`).
- **Folders are named with `dunce::canonicalize`**, never std's, which returns
  `\\?\` paths (`clippy.toml` holds it).
- **The model reads paths with `/`** (`workspace_fs::slash_spelled`), since `\`
  is an escape in bash.
- **The gate's paths are spelled the Windows way**, with Git Bash's drive mounts
  (`guard_paths::machine_drive_mounts`). The guards read no environment, so
  `guard_paths` names them the keys of a second home (`HOMEDRIVE` with
  `HOMEPATH`, or `HOME`). A line or a path is never rewritten: what runs is
  what was judged.

## Projects

A project is a name and the folders a session works in, the user's record in
their own config. One rule, `Project::find`
([`project.rs`](../sdk/agent/src/commands/project.rs)), finds it for every
frontend: by the primary folder or a worktree of it, else the folder alone. A
client passes `Project::sources` to the io capability and keeps no folder list of
its own. The sources widen what the agent may write, which is why a
repository's config cannot set them. What a user sees is in
[configuration.md](configuration.md#projects).

## The system prompt

A small local model takes each sentence literally, so:

- **State each fact once**, in the section that owns it: identity and rules in
  `sdk/agent/src/bundle/prompts/`, a capability's guidance in its own
  `instructions()` (off means nothing is left behind), workspace facts in the
  workspace block, and lists that change in the request's tail.
- **Every sentence is true of the run it is sent to.**
- **A request keeps its start.** Engines cache a prompt by its prefix, so nothing
  that changes inside a turn goes near the top.

`clients/cli/tests/request_size.rs` pins the system message's size.

## Tool metadata

Arguments derive `ToolArgs`, a result's payload derives `ToolResult`, and every
field has a `#[field(description = "...")]`. A fixed set of values is an `enum`
in the schema, not prose. `display_only(..)` names result fields only a frontend
shows: they are cut from what the model reads. A capped result says what to do
next.

The model-facing text of each tool is pinned by golden snapshots:
`UPDATE_GOLDEN=1 cargo test -p <crate> golden` rewrites one; read the diff.

`web_search` is a canonical tool: one contract in `capabilities-core`, served by
whichever plugin claims it.

## Weak-model guards

lulu is tested with small local models, so a rule a model could ignore is
enforced by the harness, not by a prompt. The guards are structural: nudges and
retries for unfinished replies, a repeat guard, a limit on thinking, read before
edit, and the evidence gates of `capability-grounding`. A message lulu writes to
the model is labelled `<lulu_notice>`, never passed off as the user's.

The repeat guard is stricter with thinking than with a reply. A false cut of a
thought costs one more request, so `ThoughtWatch` also stops loops that are not
exact copies. A false cut of a reply loses the rest of the answer, so
`RepeatWatch` stops only exact copies and the stale meter only records there.

The bad-model suite (`sdk/agent/src/run/tests/bad_model.rs`) runs a scripted
model against the real capabilities. A new guard adds a case there.

## Types and providers

Three words, kept apart:

- A **protocol** is how a request is shaped: `model::BackendProtocol`,
  `anthropic-compatible` or `openai-compatible`. There is one HTTP backend for
  each.
- A **provider** is a user's name for an endpoint (`ProviderName`), with a
  protocol and a `base_url`. A model is a `ModelRef`, a provider and an id.
  Code never branches on a name; `Config::protocol_of` resolves it.
- An **engine** is the server behind the address (`model::Engine`: Ollama, vLLM
  and others, else `Generic`).

Engine knowledge lives only in `sdk/providers/src/engine/`, one adapter per
engine. An engine is detected from the server's own answers, never from a port
or a model name. Each recorded fact is measured, documented or unknown, and
unknown changes no request (`engine/profile.rs`). An adapter reads one current
release and has no version branches. Its tests replay recorded answers in
`sdk/providers/tests/fixtures/engines/`; `lulu engine check --record DIR` saves
new ones.

A canonical tool is a `capabilities_core::ToolIdentity` variant. A tool declares
its display verb and target with its definition.

## Errors

A library's error is a type a caller can match, deriving `thiserror::Error`. The
rules are in [GUIDELINES.md](../GUIDELINES.md#errors).

- **A variant is a failure a caller or a test can tell from the others.** Its
  `#[error("..")]` is lulu's sentence, and what it interpolates is fields.
- **Someone else's words are a field, typed where they have a type** (the OS's,
  serde's, git's, a server's). A cause the sentence prints is a field named
  `error` with no `#[source]`; a cause passed through bare is
  `#[error(transparent)]`.
- **A variant that only carries words** is counted by the code standard; each
  that stays says whose words they are.
- **Names**: `<Subject>Error` for a failure, `<Subject>Refusal` where lulu said
  no, `ToolFault` for a tool call lulu could not run. A tool fails one way:
  `model::ToolFault`, whose `Display` the model reads.
- **A seam between capabilities passes the supplier's error whole**, boxed, never
  as words.
- **A `String` is fine once an error has become words for a reader**: a view's
  field, an ACP error's message. Convert once, there.
- **`anyhow` is for a program's edge**: `clients/` and `examples/` only.

## Redaction and file traversal

**Redaction** is `sdk/redaction`, applied where a request is serialized, not in
a hook. The secret shapes are the secrets guard's; `sdk/redaction` adds only a
few wider ones (`supplements.rs`), since a scrub may over-redact where a gate
must not over-ask, and takes off the line numbers, file names and diff signs a
tool puts before the lines of a private key, so the guard can read it
(`prefixed_keys.rs`). `capability-redaction` is config and `after_tool`.
The JSON documents a text begins with are scrubbed string by string, and
`edit` and `write` refuse to leave a file with more of a mark (`[redacted:…]`)
than it holds.

**File traversal** is `capabilities_core::workspace_fs`, so no tool follows a
symlink out of the workspace. Its walks honour the root's ignore files (and
those up to the top of its git tree) and skip linked worktrees of the same
repository. Never hand-roll either.

## Dependencies and licences

`deny.toml` is the policy and `cargo deny check` runs it over the whole graph.
Crates come from crates.io, with no git dependency. The allowed licences are the
permissive ones and MPL-2.0, a file-level copyleft that asks for attribution.
There is no web view and no OpenSSL (TLS is rustls). A yanked crate or a
RustSec advisory fails, unless `deny.toml` ignores it with its reason.

Each shipped binary has a notices file, `THIRD-PARTY-NOTICES-lulu.md` and
`THIRD-PARTY-NOTICES-lulu-app.md`, written by `just notices` from `Cargo.lock`
and checked by `just notices-check`.
