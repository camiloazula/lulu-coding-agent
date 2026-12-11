# Guidelines

`lulu` is a local, offline-first coding agent written in Rust. One flat agent
runs a tool-using model loop, and everything else is plugged in as a
**capability**. The core loop works with no network; networked features
degrade gracefully and never block the offline path.

This page is the short version of how the code is organised and the rules that
keep it that way. Each rule links to the page that explains it. These rules win
on any conflict with other guidance. How to build, test and submit a change is
in [CONTRIBUTING.md](CONTRIBUTING.md).

## How it fits together

The workspace has three layers:

- `clients/` - the frontends: `cli` (the `lulu` terminal UI), `acp` (an
  editor server speaking the Agent Client Protocol) and `app` (the desktop
  app, drawn by GPUI; [its design](docs/design/app.md)).
- `sdk/` - what a client builds on: the model interface (`model`), the HTTP
  backends (`providers`), and the agent (`agent`) that drives a turn.
- `capabilities/` - the features, one `capability-*` crate each: tools,
  permissions, sessions, compaction, grounding and so on.

A client talks to the agent with operations in and events out. The agent runs
the model loop and calls capabilities through hooks. The crates, what each one owns and how the layers are
enforced are in [docs/design/architecture.md](docs/design/architecture.md).

## Rules

### Structure

- **Add a feature as a capability, not as an agent edit.**
  [Architecture](docs/design/architecture.md)
- **Layers only point one way**, and a test enforces it. The app depends on
  `sdk/` and `capabilities/` only, never on `clients/cli`, and the gates build
  and test it with the rest of the workspace.
  [Architecture](docs/design/architecture.md)
- **The SDK picks no location**: a client chooses where files live.
  [Architecture](docs/design/architecture.md)
- **One capability may own each singleton resource**; alternatives share a
  `Slot`. [Architecture](docs/design/architecture.md)
- **An enum is the single source of truth for its variants**, and logic keys on
  protocol and tool-identity variants, never on a provider name.
  [Architecture](docs/design/architecture.md)
- **Two transports, any number of named providers.**
  [Architecture](docs/design/architecture.md)
- **Decompose by responsibility, not line count.**
  [Architecture](docs/design/architecture.md)
- **One word, one meaning.** A new word that names something already named
  uses that name; a word used for something else gets a glossary entry or a
  new word. [Glossary](docs/glossary.md)

### Behaviour

- **Hook order belongs to the dispatcher**, not to a capability, and tests pin
  it. [Capability hooks](docs/design/capability-hooks.md)
- **A plugin hook can make a call stricter, never grant it**: no `allow`, no
  interactive phase, and a broken hook is a panicking hook.
  [Plugins](docs/design/plugins.md)
- **Per-session state lives in `SessionState`**, never in process statics.
  [Capability hooks](docs/design/capability-hooks.md)
- **`configure` never waits on the network or a process**; teardown is async and
  bounded.
  [Capability hooks](docs/design/capability-hooks.md)
- **A session has one owner: the memory capability.** Never build a session
  path by hand. [Sessions](docs/design/sessions.md)
- **The agent only appends to turn history**; compaction rewrites memory's
  store, and the session layer only drives it. [Sessions](docs/design/sessions.md)
- **Context-budget thresholds come from `WindowPlan`**, never a free-standing
  constant. [Sessions](docs/design/sessions.md)
- **Permission is fail-safe, never fail-open.** [Approvals](docs/design/approvals.md)
- **Weak-model guards are structural** and the bad-model suite pins each one.
  [Weak-model guards](docs/design/weak-model-guards.md)
- **Every frontend shows a turn the same way**: the rules of a turn live once,
  in `agent::turn`, and a change is one PR there plus a drawing test per client.
  What two frontends would each write (typed text, provider and key
  operations, the question, shell and aside behaviour, the esc ladder) lives in
  the SDK too; a client keeps how a thing looks and which key reaches it.
  [Frontends](docs/design/frontends.md)
- **A project is found by its primary folder, in the SDK** (`agent::project`):
  a client passes the project's sources to the io capability and never keeps a
  folder list of its own. [Projects](docs/design/projects.md)
- **The system prompt states each fact once**, and a request keeps its start.
  [System prompt](docs/design/system-prompt.md)
- **Every tool describes its arguments and result with derived metadata**,
  and names the result fields only a frontend shows.
  [Tool metadata](docs/design/tool-metadata.md)

### Safety

- **No `unsafe`**: it is forbidden workspace-wide.
  [Architecture](docs/design/architecture.md)
- **The model's commands run in the OS sandbox** where the platform has one,
  and a sandbox that cannot be applied runs nothing. Every program built on
  the SDK calls `capability_io::sandbox::enter()` first in `main`. The user's
  `!cmd` is not sandboxed. [Sandbox](docs/design/sandbox.md)
- **Redaction is mandatory and final**, applied where a request is serialized.
  [Architecture](docs/design/architecture.md)
- **All workspace file traversal goes through
  `capabilities_core::workspace_fs`.** [Architecture](docs/design/architecture.md)
- **Dependencies are permissive, and the notices travel with the binary.**
  A crate must carry a licence on the allow list in `deny.toml` (MIT, Apache-2.0,
  BSD and MPL-2.0, a file-level copyleft that asks for attribution only, among
  them); no GPL, AGPL, LGPL or source-available licence, and `just deny` fails
  on one. A dependency change regenerates the notices files
  (`just notices`), and `just notices-check` fails when they are stale.
  [Architecture](docs/design/architecture.md)
- **Do not re-enable the disabled clippy lints**, and gate a deliberate panic
  behind `#[allow(..., reason = "...")]`.
  [Architecture](docs/design/architecture.md)

### Tests

- **Extend the existing harnesses before mocking a neighbour**, and the
  coverage floor never goes down. [Frontends](docs/design/frontends.md),
  [CONTRIBUTING.md](CONTRIBUTING.md#the-gates)
- **An app test waits for the window with `bridge::settle`**, and what
  reaches the window from another thread crosses in `bridge::channel`.
  [Architecture](docs/design/architecture.md)
- **A change to what the TUI draws updates [its spec](docs/design/tui.md) and
  its golden screens**, and a change to what the app draws updates
  [its spec](docs/design/app.md) and its screenshot references; a change to
  what ACP sends updates [acp.md](docs/design/acp.md).

## Where to look

- Design pages: [docs/design/](docs/design/). The ones above, plus
  [engines](docs/design/engines.md) (what lulu knows about each local
  engine) and [model references](docs/design/model-ref.md).
- Design docs describe what is built. The repository holds no backlog,
  roadmap or list of future work.
- What belongs here: only what the code and `cargo`/`clippy` cannot tell you.
- A convention a coding agent gets wrong: add the fix here, as one line, with
  its detail on a design page.
