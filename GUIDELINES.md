# Guidelines

`lulu` is a local, offline-first coding agent written in Rust. One flat agent
runs a tool-using model loop, and everything else is plugged in as a
**capability**. The core loop works with no network; networked features
degrade gracefully and never block the offline path.

This page holds every rule. A rule with more to it than its line links to the
page that explains it, and these rules win on any conflict with other guidance.
The layers and crates are described in
[docs/design/architecture.md](docs/design/architecture.md); how to build, test
and submit a change is in [CONTRIBUTING.md](CONTRIBUTING.md).

## Rules

### Structure

- **Add a feature as a capability, not as an agent edit.** A `capability-*`
  crate implementing `Capability`; its `#[tool]` crate needs `serde_json` as a
  real dependency, never a dev-dependency.
  [Architecture](docs/design/architecture.md#capabilities-and-the-sdk)
- **Layers only point one way**, and a test enforces it. The app depends on
  `sdk/` and `capabilities/` only, never on `clients/cli`.
  [Architecture](docs/design/architecture.md#the-layers)
- **A capability crate keeps one layout**: `lib.rs` a map, the type and its
  impls in `capability.rs` (its hook and resource impls in `capability/*.rs`
  when it would pass 800 lines), every hook trait it implements named in its
  `hooks`; a test enforces it.
  [Architecture](docs/design/architecture.md#a-capability-crate)
- **The SDK picks no location**: a client chooses where files live.
  [Architecture](docs/design/architecture.md#capabilities-and-the-sdk)
- **One capability may own each singleton resource**; alternatives share a
  `Slot`. [Architecture](docs/design/architecture.md#capabilities-and-the-sdk)
- **A capability owns its config defaults**; boot writes the global doc only,
  never a project-scoped key back.
  [Architecture](docs/design/architecture.md#capabilities-and-the-sdk)
- **Keep the structured-output path** (`Runner<D, O>`, `_return_output`, the
  repair ladder), though only tests use it today.
  [Architecture](docs/design/architecture.md#capabilities-and-the-sdk)
- **An enum is the single source of truth for its variants**: no parallel
  `const` arrays of its values (use `ALL` and `as_str`), and tables keyed by the
  variant, not by magic strings.
- **Logic keys on protocol and tool-identity variants** (`BackendProtocol`,
  `ToolIdentity`), never on a raw string or a provider name.
  [Architecture](docs/design/architecture.md#types-and-providers)
- **Two transports, any number of named providers.**
  [Architecture](docs/design/architecture.md#types-and-providers)
- **A capability with hooks or resources stays in-tree**; one that is only
  tools may leave as a first-party plugin behind lulu's egress proxy.
  [Architecture](docs/design/architecture.md#the-crates)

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

- **No `unsafe`**: it is forbidden workspace-wide (`unsafe_code = "forbid"`).
- **The model's commands run in the OS sandbox** where the platform has one,
  and a sandbox that cannot be applied runs nothing. Every program built on
  the SDK calls `capability_io::sandbox::enter()` first in `main`. The user's
  `!cmd` is not sandboxed. [Sandbox](docs/design/sandbox.md)
- **Redaction is mandatory and final**, applied where a request is serialized.
  [Architecture](docs/design/architecture.md#redaction-and-file-traversal)
- **All workspace file traversal goes through
  `capabilities_core::workspace_fs`**; never hand-roll symlink handling.
  [Architecture](docs/design/architecture.md#redaction-and-file-traversal)
- **Dependencies are permissive, from crates.io, with no git dependency.** A
  crate must carry a licence on the allow list in `deny.toml` (permissive ones
  and MPL-2.0, a file-level copyleft that asks for attribution only); no GPL,
  AGPL, LGPL or source-available licence. The notices travel with each binary:
  a dependency change runs `just notices` in the same pull request.
  [Architecture](docs/design/architecture.md#dependencies-and-licences)

### Tests

- **Extend the existing harnesses before mocking a neighbour**, and the
  coverage floor in the `justfile` never goes down.
  [Frontends](docs/design/frontends.md)
- **An app test waits for the window with `bridge::settle`**, and what
  reaches the window from another thread crosses in `bridge::channel`.
  [Architecture](docs/design/architecture.md#the-crates)
- **A test file mirrors the module it tests**: `x.rs` and `x/tests.rs`, and
  past 800 lines `x/tests.rs` is the map and its tests are
  `x/tests/<topic>.rs`; a scenario across modules is `tests/<topic>.rs`. An
  inline test module over 80 lines is `x/tests.rs` too. The `long-file`
  ratchet counts a test file over 800 lines, and the `inline-tests` limit
  holds an inline module to 80 (both below).
  [Contributing](CONTRIBUTING.md#where-a-test-goes)
- **A test's setup sits beside it or in a named fixture, and no shared fake
  branches on what a test sends it**: the ACP fake plays the script each test
  declares. Review holds this; nothing counts it.
  [Frontends](docs/design/frontends.md#harnesses-to-extend-before-mocking-a-neighbour)
- **A long scenario is a fixture with a method for each part** (the app's
  `TwoWorkspaces` and `ProjectWorkspace`), not one function past the line
  limit: clippy's `too_many_lines` holds the limit, and the
  `expect-too_many_lines` ratchet counts each exception (below).
  [Frontends](docs/design/frontends.md#harnesses-to-extend-before-mocking-a-neighbour)
- **A test holds no claim inside a real-time limit**: what can be waited for
  by its own signal (a request seen, a file written, a process gone) is waited
  for that way; a limit a test must run past is followed only by what is
  certain by then, and one it must stay inside is 30 s or more. Review holds
  this; nothing counts it.
  [Contributing](CONTRIBUTING.md#where-a-test-goes)
- **A change to what the TUI draws updates [its spec](docs/design/tui.md) and
  its golden screens**, and a change to what the app draws updates
  [its spec](docs/design/app.md) and its screenshot references; a change to
  what ACP sends updates [acp.md](docs/design/acp.md).

### Names

Eight rules, one line each; the limits a machine holds are spelled out under
[Code standard](#code-standard).

- **One word, one meaning.** A new word that names something already named
  uses that name; a word is not given a second meaning: the glossary's list
  of words used twice only shrinks, and a sibling module is not another's
  plural or synonym *(ratchet: `word-collision`; limit: `glossary-type`,
  `sibling-names`)*. The `code_standard` test also fails when the glossary
  cites a path that is gone or an item its file does not declare; review
  adds a pair of synonyms when it finds one. [Glossary](docs/glossary.md)
- **A type name and a file name are unique in their package**
  *(limit: `duplicate-type-name`, `duplicate-file-name`)*.
- **No history in a name or a comment**: no ticket, audit or rule number; a
  comment says what the code guards against *(limit: `ticket-number`,
  `audit-tag`, `rule-number`)*.
- **A capability's type is named from its id**: `<slot>-<impl>` filling that
  slot is `<Impl><Slot>` (`io-local` is `LocalIo`, `web-fetch-direct` is
  `DirectWebFetch`), any other id is `<Id>Capability`; the type follows the
  id, which config files name. A test enforces it
  (`clients/cli/tests/architecture/capability_names.rs`).
- **A name says what the thing is or does**, with no vague verb or suffix
  *(ratchet: `vague-name`)*; a name outside its lists is review's.
- **A name is written in full words** *(clippy: `min_ident_chars`,
  `many_single_char_names`, `disallowed_names`; limit: `short-name`)*;
  that a full word is the right one is review's.
- **A `bool` parameter is a named type**: at most three per function, and a
  call passes at most one bare `true` or `false` *(clippy:
  `fn_params_excessive_bools`; ratchet: `bool-literals`)*; one `bool`
  parameter is review's.
- **The same thing has the same name everywhere**: a parameter of a type of
  `PARAM_WORDS` is named the type's word *(limit: `param-name`)*; other
  types, locals and fields are review's.

## Code standard

- **What clippy cannot check is a ratchet**: the `code_standard` test
  (`clients/cli/tests/code_standard/`) counts each rule marked *(ratchet)*
  below, per file, type or package, and fails
  when a count differs from `clients/cli/tests/code_standard/baseline.tsv`.
  New code keeps the rule; old code is fixed over time, and its row lowered.
  A rule marked *(limit)* has no row left: the test fails on any count of
  it, and the baseline cannot take one back (`ratchet::LIMITS`). A place (a
  package, a folder or one key) that has emptied a rule of shape is held at
  zero for it the same way while the rule has rows elsewhere
  (`ratchet::HELD`); a row it keeps on purpose, by a decision its design
  page states, is listed by its key with its count and cannot grow past its
  count (`ratchet::KEPT`).
- **Decompose by responsibility.** The smell is a giant *method*: a
  function that does several jobs, which the 120-line limit below catches.
- **`dbg!`, `unimplemented!` and `mem::forget` are `deny`**;
  `unwrap`/`expect`/`panic` are `warn` in production (idiomatic in tests).
  Prefer `Result` and `?`; gate a deliberate panic behind
  `#[expect(clippy::expect_used, reason = "...")]`.
- **A lint exception is `#[expect(<lint>, reason = "...")]`, never `#[allow]`**
  (`clippy::allow_attributes`, `clippy::allow_attributes_without_reason`): an
  expectation fails once the code no longer needs it. An inner `#![allow]`
  stays only for a lint that fires on some builds and not under clippy
  (`linker_messages`), or in some of the crates that share a module and not
  others (`dead_code` in `clients/cli/tests/common`) *(ratchet:
  `inner-allow`)*. An `expect` or `allow` (also inside `cfg_attr`) of one of
  the limits below (lines, parameters, `bool`s, one-letter names, glob
  imports) is counted per file and lint, so no new one silences a limit
  *(ratchet: `expect-<lint>`; a limit for the lints with no row left)*.
- **A function is at most 120 lines** (`clippy::too_many_lines`, limit in
  `clippy.toml`). A longer one carries
  `#[expect(clippy::too_many_lines, reason = "...")]`, which fails once the
  function fits.
- **A function takes at most 6 parameters** (`clippy::too_many_arguments`,
  `too-many-arguments-threshold` in `clippy.toml`): values that travel together
  become a named struct.
- **A function takes at most 3 `bool` parameters**
  (`clippy::fn_params_excessive_bools`, clippy's default limit): a choice is an
  enum. A call passes at most one bare `true` or `false` (also after a
  turbofish): two say nothing at the call site, so the callee takes a named value *(ratchet:
  `bool-literals`, tests included)*. One `bool` parameter is review's: named
  for what `true` means, or an enum when the call does not say.
- **No one-letter names but `i`, `j`, `n`, `x` and `y`**
  (`clippy::min_ident_chars`, `allowed-idents-below-min-chars` in
  `clippy.toml`), and at most 4 one-letter bindings in a scope
  (`clippy::many_single_char_names`).
- **A name is written in full words**: no short form of the list
  `disallowed-names` in `clippy.toml` (`ws`, `cap`, `fx`, `sid`, `req`,
  `msg`, `cmd`, `opts` and more) as a binding, parameter, field or use, raw
  (`r#ws`) too, tests included; a field or method after `.` and a name after
  `::` are another's and not read (`clippy::disallowed_names` for a binding,
  *limit: `short-name`* for every use). The code keeps its own
  short words: `cfg`, `ctx`, `cx`, `tx`, `rx`, `id`, `io`, `fs`, `ui`, `os`,
  `op`, `at`, `ch`, `buf`, `tmp`, `pid`, `env`, `dir`, `args`, `def`, `src`,
  `len`, `fmt`, and the geometry pairs (`dx`, `dy`, `sx`, `sy`).
- **The same thing has the same name everywhere**: a parameter of a type of
  `PARAM_WORDS` (in `clients/cli/tests/code_standard/names.rs`), also through
  the file's type alias and in a closure that writes its type, is named the
  type's word or ends in `_<word>` (`session_view: &SessionView`,
  `left_session_view`, `cfg: Arc<Config>`), tests included; a type joins the
  table when review finds it under a second name *(limit: `param-name`)*.
- **Imports are named, not globbed** (`clippy::wildcard_imports`);
  `use super::*` in a test module is fine.
- **A file is at most 800 lines, tests included** *(ratchet: `long-file`,
  the set of files over it)*.
- **An inline test module is at most 80 lines**, from `mod` to its closing
  brace; a longer one is a file of its own, `x/tests.rs` beside `x.rs`
  *(limit: `inline-tests`, production files)*. `cfg(all(test, …))` and
  `cfg(any(test, …))` are test modules too, and so is one in a function
  body; one in a macro's body is not read, and a module the scan cannot read
  fails it.
- **A crate's root file is a map**: the `src/lib.rs` or `src/main.rs` of a
  package under `clients/`, `sdk/` or `capabilities/` declares no `struct`,
  `enum`, `union` or `impl` (an inline module's neither): it holds `mod`,
  `use`, constants and the entry functions, and each type lives in a file
  named for it *(limit: `root-type`, production code)*.
- **A struct has at most 20 named fields** *(ratchet: `wide-struct`)*.
- **A module has at most 20 child modules**: past that, its children are
  grouped by subject, each group a folder with a map file *(ratchet:
  `wide-module`, production code, a `#[cfg(test)]` module not counted)*.
- **Two sibling modules do not share a meaning**: not a word and its plural
  (`popover`, `popovers`), nor two words of one group of synonyms
  (`ending`, `finish`; the groups are `SYNONYMS` in
  `clients/cli/tests/code_standard/names.rs`, and review adds a pair when it
  finds one) *(limit: `sibling-names`, production code)*.
- **A name says what the thing is or does**: no module named `utils`,
  `helpers`, `common`, `support`, `types`, `manager` or `handlers`; no type
  ending `Manager`, `Helper`, `Info`, `Handler`, `Wrapper` or `Impl`, nor one
  named `Base`; no function named `handle`, `process`, `execute`, `go` or
  `work`, beginning `handle_`, `do_` or `run_with_`, or ending `_inner`, `_impl`,
  `_helper` or `_2` (the lists are in
  `clients/cli/tests/code_standard/names.rs`). `*Data` is fine: a tool's
  result type says which. A test's name is a sentence and is not read
  *(ratchet: `vague-name`, production code)*.
- **A type's inherent `impl` lives in the file that declares it, or in the
  file that declares one of its parts**: a file that wants behaviour on
  another type declares a smaller type of its own (a struct with named
  fields, or an enum). When the type holds that smaller type by value in a
  field, or holds a part that holds it, to any depth, the file that
  declares the part may hold the `impl` that ties the part to the whole;
  what changes only the part is the part's method *(ratchet:
  `foreign-impl`, production code)*. A part is declared in the file that
  holds its methods: `Transcript` keeps the calls of its turn's steps in
  `StepCalls`, declared in `sdk/agent/src/turn/step_calls.rs` beside the
  methods that follow them, and the reply so far in `ReplySoFar`, in
  `turn/draft.rs`; `SessionView` keeps its composer's queue in `Outbox`,
  a part of its `Composer`, and sending is a method of the view beside it
  in `views/composer/outbox.rs`.
- **File names and type names are unique within a package**, apart from
  `mod.rs`, `lib.rs`, `main.rs`, `tests.rs` and `build.rs` *(ratchet:
  `duplicate-file-name`, `duplicate-type-name`, production code)*.
- **No audit, rule or ticket numbers in the code**: no audit tag (a severity
  letter and a number in brackets, or `(Fix A)`), no rule number in a name
  (`r11_feedback`, `mod r12`, `r12.rs`) or as a word in a comment (`R11`),
  and no ticket number in a comment (`#388`; a code span quotes what the code
  shows, `[Image #10]`, and is not read): a comment says what the code
  guards against, and the history is `git log`'s *(limit: `audit-tag`,
  `rule-number`, `ticket-number`)*. A doc's section number (`§9.12`) points
  into the repository and stays.
- **The app matches keys only in its keymap** (`clients/app/src/keymap.rs`
  and `clients/app/src/keymap/`): no `.key.as_str()`, `.key == "…"` or
  `.key_char` outside the app's keymap *(limit: `raw-key`, production
  code)*.
- **A function that draws takes no view by `&mut`**: in the app, a function
  or method returning an element takes `&` a type with `impl Render` (`&self`
  for its own methods), so a draw reads what an update wrote; only the
  `render` of `impl Render` and `impl RenderOnce` is exempt; and a function
  that draws the terminal (`clients/cli`, a parameter whose type ends in
  `Frame`) takes the frame and nothing else by `&mut`, `&mut self` neither
  *(limit: `mutable-draw`, production code)*.
- **One helper per decision**: a poisoned lock is taken back through
  `RecoverPoisonedLock` (`sdk/poisoned-lock`), never by hand, and a text is
  cut at a character's edge with std (`str::floor_char_boundary`,
  `str::ceil_char_boundary`, `char_indices`, `split_at_checked`,
  `get(..at)`), never by an `is_char_boundary` call
  *(limit: `poison-recovery`, `char-boundary`)*.
- **The clippy opt-outs in `Cargo.toml` are deliberate**; change one only
  with a reason.
- **tokio features are enumerated, not `full`**: add a new module's feature to
  `[workspace.dependencies].tokio`.

### Errors

An error is a type a caller can match: what a variant holds, where a `String`
is fine and where `anyhow` is are in
[Architecture](docs/design/architecture.md#errors).

- **An error is never text**: no `Result<_, String>` or `Result<_, &str>`
  (nor `Box<str>`, `Cow<str>`) in production code, in a signature, a field,
  an alias or a body: callers match an error's variants, not its prose
  *(limit: `string-error`, production code)*.
- **A variant says what failed**: one that only carries words (one field of
  text, shown as itself) is counted, and its commit says whose words they
  are *(ratchet: `opaque-error`, production code)*.
- **Code does not branch on words written for a reader**: an error's,
  a refusal's or a result's words tested against a literal (`contains`,
  `starts_with`, `==` and their like) are counted; match a variant instead.
  The net has wide holes, and review holds the rest *(ratchet:
  `prose-match`, production code)*.
- **An error is not made text on its way up**: a `map_err` that only turns
  an error into words (`error.to_string()`, a `format!`) is counted; the
  error keeps its type until the code that shows it *(ratchet:
  `stringified-error`, production code)*.
- **`anyhow` is for a program's edge**: only `clients/` and `examples/`
  depend on it, and a library returns an error a caller can match; a test
  enforces it (`clients/cli/tests/architecture/program_edge.rs`).

## Where to look

- Design pages: [docs/design/](docs/design/). The ones above, plus
  [engines](docs/design/engines.md) (what lulu knows about each local
  engine) and [model references](docs/design/model-ref.md).
- Design docs describe what is built. The repository holds no backlog,
  roadmap or list of future work.
- What belongs here: only what the code and `cargo`/`clippy` cannot tell you.
- A convention a coding agent gets wrong: add the fix here, as one line, with
  its detail on a design page.
