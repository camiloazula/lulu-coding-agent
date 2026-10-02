# Roadmap: ACP parity

Status: finished 2026-10-02 (PRs #123–#131). Left in place for the next
roadmap to replace; what the rows left out is under "Left for later".

Agreed 2026-10-02. This file is a plan, not a description of the code;
`GUIDELINES.md` remains the authority for how the code works today, and
`docs/design/tui.md` (the spec) for what a turn looks like. Work through it
top to bottom: take the first unchecked PR, do it, tick it, repeat. It is
written so that one agent runs it from the first row to the last with no one
to ask.

It replaces the TUI review roadmap (finished 2026-10-02, PRs #115–#121);
that text is in git history.

## Why

The TUI is the source of truth for every lulu UI, and after the TUI review
it follows its spec. ACP (`clients/acp`, what an editor like Zed talks to)
does not yet show a turn the way the TUI does:
- a deny does not stop the turn;
- a step carries no meta, an edit no diff, and a turn ends with no footer;
- problems read `⚠ …` with no way forward;
- `Compacted` is dropped;
- its command list is a hand-kept copy that knows neither `/effort`, `/mode`,
  `/resume` nor `--save`, and deletes a session without asking;
- `/aside` exists only in the TUI.

This roadmap closes those gaps, so an editor and the terminal read the same
turn in the same words. It also picks up what the TUI review left for later.

## The goal, as checks

1. **One home for every word both clients say.** Durations, token counts,
   the turn footer, a step's size, a failed run's output rows, the problem
   titles and their hints live in `sdk/agent`; `clients/cli` and
   `clients/acp` call them and keep no copy. A test fails on a duplicated
   problem title or footer format in either client.
2. **A deny stops the turn in every interactive frontend.** ACP's reject
   cancels the turn, as the TUI's `Deny, and tell Lulu why` does, and its
   permission options read as the question card's (§9.11).
3. **A step reads the same.** An ACP tool call's title is the step's words;
   on completion it carries the step's meta (`112 lines · 12ms`, `exit 101`),
   an edit or a new file carries `ToolCallContent::Diff`, and a failed run
   carries the same rows the TUI's `└` lines show.
4. **A turn ends the same.** ACP sends the turn footer, the `▲` / `✗`
   problem titles with their hints, the agent-gone row, and relays
   `Compacted` as the TUI's notice.
5. **One command table.** The builtin commands (name, description, usage,
   aliases, keywords, scope) are one table in `sdk/agent`. The TUI and ACP
   each map it to their handlers, and ACP's advertised list is derived from
   it; `ACP_LOCAL_COMMANDS` is gone. ACP accepts the canonical names
   (`/mode`, `/effort`, `/resume`, `/keys`, `/settings`) with the old ones
   (`/permissions`, `/thinking`, `/session`) as aliases, honours `--save`,
   and asks before deleting a session.
6. **`/aside` in both clients.** The side agent lives in `sdk/agent`, on the
   stateless path; ACP answers `/aside <question>` without touching the
   conversation.
7. **The TUI review's leftovers are closed** (PR 8 below).

## Ground rules

**Workflow**
- `main` is PR-only. One PR per row below, in order. Branch from an
  up-to-date `main`, named `<type>/<short-name>` (`feat/`, `fix/`,
  `refactor/`, `test/`, `docs/`, `chore/`).
- Work in a git worktree under `.claude/worktrees/<short-name>`:
  `git pull --ff-only` on `main` in the main checkout, then
  `git worktree add .claude/worktrees/<short-name> -b <type>/<short-name> main`.
- The PR title is a conventional commit, for example
  `fix(acp): a reject stops the turn`. The body links the PR's row here and
  names the spec sections it touches.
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
- Run cargo with the pinned toolchain: `PATH="$HOME/.cargo/bin:$PATH"`
  (Homebrew's newer cargo comes first on PATH and ignores
  `rust-toolchain.toml`).
- Before gating a new worktree with a shared target dir, run
  `cargo clean -p capability-io -p capability-workspace-context -p lulu`:
  their tests read files through `CARGO_MANIFEST_DIR` and otherwise keep a
  deleted worktree's path.
- `just verify`: must pass before every push.
- `just deny`, `just msrv`.
- `just coverage` (floor 70%, never lowered). It is slow: run it once per
  PR, after the review step.
- `just debt` must not go up (0 today).
- **Visual check** for any PR that changes what the TUI draws: run the
  golden screens, read the diff of every changed golden against the spec
  section it draws, and bless them only when the change is the one the row
  asks for (`cargo test -p lulu --all-features -- --ignored
  bless_the_golden_screens`). The PR body lists the goldens that changed and
  why. Most rows here change no golden.
- `just dogfood` is not needed for any row here (no run-loop, prompt or
  guard changes).

**Code rules**
- **Rust only.** No Python, bash or JS added to the repository.
- **The layers hold** (`clients/cli/tests/architecture.rs`): `acp` cannot
  depend on `cli`, so anything both clients use moves into `sdk/agent`
  (never into a client). Capabilities never use `agent`.
- **Every frontend shows a turn the same way.** A changed `AgentEvent`
  handling lands in the TUI, ACP and one-shot in the same PR, with a test in
  each (`events/agent_events.rs`, `clients/acp/src/protocol_tests.rs`, the
  one-shot tests in `clients/cli/src/main.rs`). The ACP wire tests drive the
  real handlers over an in-memory duplex; extend them, and
  `clients/cli/tests/acp_stdio.rs` where a row changes what goes over stdio.
- **The spec, the code and the goldens change together.** PR 1 adds
  `docs/design/acp.md`: how each §9 component of the TUI spec maps to ACP.
  Every later row updates the sections it changes there, and `tui.md` where
  the TUI changes.
- **`GUIDELINES.md` is at its size budget**
  (`this_repository_injects_its_guidelines`). Any addition is paid for by
  tightening existing text; never raise the budget. When a rule changes,
  `GUIDELINES.md` changes in the same PR.
- **No wording invented in a client.** A word an editor reads that the TUI
  also shows comes from `sdk/agent`; an ACP-only word (an option label the
  TUI has no row for) is named in `docs/design/acp.md`.

**Decisions already made.** Don't reopen these.

| Decision | Applied in |
|---|---|
| The TUI review's decisions (inline viewport, one sheet, the key grammar, canonical command names, `bypass` in the Shift+Tab cycle, nothing released) | earlier roadmaps |
| ACP keeps holding answer text until its segment ends (a tool call, a thought, the end of the run). Grounding, a draft gate, is loaded by default, and ACP cannot take back a chunk it sent; thoughts keep streaming live. Streaming the answer token by token waits for message retraction in ACP, or for a turn with no draft gate (see "Not in this roadmap") | all |
| Shared words go in a new module `sdk/agent/src/present.rs`, re-exported as `agent::present`; `clients/cli/src/format.rs` keeps its names as re-exports, so §8's "one formatter each (`format.rs`)" stays true for the TUI | PR 1 |
| A deny stops the turn in the frontends, not the session layer: the TUI already sends `AgentOp::Cancel` after a deny, and ACP does the same. One-shot keeps denying without a stop (no one is there to type the reason; the model explains the refusal) | PR 2 |
| ACP's permission options: `Allow once`, `Allow <rule> for this session` (when a rule covers the call), `Deny, and tell Lulu why`, the question card's words (§9.11) | PR 2 |
| An ACP step's meta goes in its title on completion (`Read src/main.rs · 112 lines · 12ms`), joined with the ` · ` fact separator; ACP has no meta field | PR 3 |
| The turn footer goes to the editor as the turn's last thought chunk, never into the message, so a copied answer carries no footer | PR 4 |
| Problems keep going out as message chunks, now in the TUI's shape: glyph and title, the cause, then the hints. The hints name commands, never keys: `enter resume` becomes `send a message to resume`, `enter try again` becomes `/retry try again` | PR 4 |
| The command table moves into `sdk/agent` as an enum (`agent::commands::Builtin`) with its data; each client maps a variant to its handler, the TUI to its shortcut. The enum is the single source of its variants (GUIDELINES) | PR 5 |
| ACP's command names become canonical: `/mode`, `/effort`, `/resume`, with `/permissions`, `/thinking`, `/session` as aliases; §10's "ACP keeps its own …" sentence goes | PR 6 |
| In ACP, `/keys` lists the commands (an editor has no lulu keys), `/settings` prints the session's settings as the `/status` table does, and `/session delete` asks through `session/request_permission` with `Delete` / `Keep` | PR 6 |
| The side agent moves to `sdk/agent` and stays a second, tool-less agent on the stateless path: never an `AgentOp`, never in the session's op queue | PR 7 |

**When something is not covered here or in the spec:** do not stop. Pick
the option closest to the spec's principles (§3: one column, detail on
demand, one sheet, one key grammar, one glyph one meaning, state stays
visible), the smaller change, and the one that keeps every frontend the
same. Write the choice and the reason in the PR body and in an *As built*
note on the row. If a gate can only go green by lowering a bar (coverage,
a lint, `debt`, deleting or weakening a test, raising the guide budget),
leave that one change out, finish the rest of the row, and record in the
*As built* note what was left out and why. If the ACP schema cannot carry
what a row asks, send the nearest thing it can and record it. Never leave a
row half-merged: a PR is merged whole or closed with its reason on the row.

## How the roadmap runs

One agent, one PR at a time, in a fresh worktree per PR.

| Step | What |
|---|---|
| 1 | Read this file (all of it the first time), `GUIDELINES.md`, the spec sections the row names, and `docs/design/acp.md` once it exists. Create the worktree from an up-to-date `main`. Record `just debt`. |
| 2 | Build the row with its tests. Check every *Accept* line against the code before moving on. |
| 3 | Run `just verify`, `just deny`, `just msrv`, the visual check, `just debt`. Fix until green. |
| 4 | Review: a subagent on `fable` gets the diff, the row, the spec sections and `GUIDELINES.md`, and reviews as a reviewer would (correctness, every frontend the same, wire tests that really check the behaviour, no bar lowered, no word invented in a client). Apply what it finds; rerun step 3. At most two rounds, then record what is still open in the PR body and go on. |
| 5 | `just coverage`. Push, open the PR with the gate results (`gh pr create`), wait for CI, merge it (`gh pr merge --squash --delete-branch`), `git pull --ff-only` on `main`, remove the worktree, tick the row (in the next PR). |

Models: the session runs on whatever model it was started with and never
changes it. Step 4 runs in a subagent on `fable`. PR 5's implementation
(step 2) also runs in a subagent on `fable`, in the row's worktree, with
the session running the gates. If that model is not available, do the step
in the session and say so in the PR body.

Context rules: state between PRs lives only in `main`, this file and the
PRs. Each row says everything it needs.

## Phases and PRs

Size: S under a day, M a few days, each including tests. Paths are as of
#121 (5714eef); find the code by the names if they have moved.

### Phase 1. Shared words

- [x] **PR 1. One home for the words both clients say.** (M) Spec §8, §9.6,
  §9.10; new `docs/design/acp.md`. Touches `sdk/agent`, `clients/cli`.
  No visible change.
  - New `sdk/agent/src/present.rs` (`agent::present`) with the bodies of:
    - `clients/cli/src/format.rs`: `duration`, `tokens`, `FACT_SEPARATOR`;
    - the turn footer (`turn/render.rs` `render_stats_block`'s words:
      `5.4s · 1.8k in · 312 out`), as `present::footer(elapsed_ms, in, out)`;
    - `turn/step.rs` `size` (a step's `112 lines`, `4 matches`, `exit 101`)
      and `output` (a failure's rows), keyed on `ToolIdentity`;
    - the file change a write or edit result reports
      (`turn/diff_render.rs` `capture`: path, before, after), as
      `present::file_change`;
    - the problem titles (`turn/render/problem.rs`: `The turn failed`,
      `Lulu could not run the turn`, `The agent stopped unexpectedly`) and
      their hint pairs (`/retry start over`, `/model try another model`,
      `/model change provider`, `/exit quit`).
  - The TUI calls them: `format.rs` re-exports `duration`, `tokens`,
    `FACT_SEPARATOR`; `turn/step.rs`, `turn/diff_render.rs`,
    `turn/render.rs` and `turn/render/problem.rs` call `agent::present`.
    The TUI's `Verb` keeps folding and the diff's rendering.
  - `docs/design/acp.md`: one short section per TUI component that ACP
    shows (§9.4 your message, §9.5 reasoning, §9.6 step, §9.7 edit and
    diff, §9.8 assistant text, §9.9 notice, §9.10 problem states, §9.11
    question card, §9.17 aside, §10 commands), each saying what ACP sends
    today. Later rows rewrite their sections. Link it from `tui.md`'s
    preamble.
  *Accept:*
  - `grep -rn "fn duration\|fn tokens" clients/` finds no definition.
  - A test in `sdk/agent` pins `present::footer`, `size`, `output` and the
    problem titles; the TUI's tests and every golden pass unchanged.
  - A source scan (as the glyph test does) fails if `clients/acp` or
    `clients/cli` production code holds a string literal equal to a
    `present` problem title.
  *As built* (#123): `present::size` and `output` take a `present::Step`
  (`Call(Option<ToolIdentity>)`, or `Shell` for the user's own `!cmd`,
  whose "keeps its whole output" rule is §9.6's) rather than a bare
  `ToolIdentity`. `Problem` (`Incomplete { again }`, `Failed`, `NotRun`,
  `AgentGone`) carries `title()` and `hints()`; the incomplete titles are
  the runtime's own constants. `format.rs` also re-exports `footer`. The
  scan (`clients/cli/tests/shared_words.rs`) flags any literal that
  *contains* a title, and the footer's `{} in` / `{} out`; the duration,
  token and footer tests moved to `present/tests.rs` with their bodies.

### Phase 2. A turn reads the same

- [x] **PR 2. A reject stops the turn.** (S) Spec §9.11; `acp.md` §9.11.
  Touches `clients/acp`.
  - `clients/acp/src/turn.rs` `request_permission`: options `Allow once`,
    `Allow <rule> for this session`, `Deny, and tell Lulu why` (ids
    unchanged).
  - `run_agent_turn`, on a deny: send `ApprovalResponse { Deny }`, then
    `AgentOp::Cancel` (as `clients/cli/src/events/key_action.rs`
    `approval_ops` does), and end the prompt `StopReason::Cancelled`. The
    next prompt resumes the turn as the TUI's next message does.
  *Accept:*
  - `protocol_tests.rs`: a scripted approval answered with the reject
    option sends `Deny` then `Cancel` and ends `Cancelled`; an allow still
    lets the turn run on; the option labels are the three above.
  - The TUI's and one-shot's tests are unchanged and pass.
  *As built* (#124): the card's choice words live in `agent::present`
  (`ALLOW_ONCE`, `ALLOW_FOR_SESSION`, `DENY_AND_SAY_WHY`) and the deny's
  ops in `AgentOp::answer_approval`, which the TUI's `approval_ops` calls
  too. ACP also marks the denied call `failed` at once (the real agent
  asks before `ToolStart`, and the stop lands before the call's end, so
  the editor's entry stayed pending), and now reads past a turn's error
  to its `TurnIdle`: left unread, it ended the next prompt at once, which
  broke "the next prompt resumes the turn". `acp_stdio.rs`'s reject test
  now expects the stop.

- [x] **PR 3. A step carries its meta, its diff and its failure.** (M) Spec
  §9.6, §9.7; `acp.md` §9.6, §9.7. Touches `clients/acp`.
  - `ToolEnd` → `ToolCallUpdate`: the title becomes the step's words plus
    its meta (`present::size`, the elapsed time from the call's start,
    joined by `FACT_SEPARATOR`); keep a per-call start instant beside the
    `titles` map.
  - An `edit` or `write` that reports a file change sends
    `ToolCallContent::Diff { path, old_text, new_text }` from
    `present::file_change` (a new file has no old text) instead of the
    summary text.
  - A failed step's content is `present::output`'s rows (a run's last 3
    lines, else the error), not `translate::tool_result_summary`; that
    function stays only where nothing else applies, or goes.
  - `history.rs` (`session/load` replay) sends the same content for a
    replayed call; the replay has no timings, so its title carries the size
    only.
  *Accept:*
  - `protocol_tests.rs`: a `read` ends titled `Read a.rs · 3 lines · …`;
    an `edit` sends a diff content with old and new text; a failing `bash`
    sends its last 3 output lines; a replayed edit sends the same diff.
  - `acp_stdio.rs` still passes.
  *As built* (#125): the update is built in `clients/acp/src/step.rs`
  (`settled`, live and on replay); `agent::present` gained `meta` and
  `with_meta`, and the TUI's step row builds its meta through them too
  (`turn/step.rs` `meta` replaced `size`). A `write` that replaced a file
  is titled `Edit` on completion, as the TUI says (§9.7); the title
  carries no `+N −M` (the editor draws the diff and its counts). A diff's
  path is made absolute against the thread's folder, on replay the load
  request's (the saved cwd is only reachable through a full listing).

- [x] **PR 4. A turn ends the same.** (M) Spec §9.9, §9.10; `acp.md` §9.8,
  §9.9, §9.10. Touches `clients/acp`, `clients/cli` (one-shot, where its
  words come from `present`).
  - On `Done`, after the message: the footer (`present::footer`, the
    elapsed time from the prompt's start) as the turn's last thought chunk.
  - `TurnIncomplete`: `▲ <title>`, the cause, then `send a message to
    resume · /retry start over · /model try another model` (no resume hint
    on the second strike), from `present`; replaces `⚠ {notice}`.
  - `Error`: `✗ The turn failed` (or `Lulu could not run the turn`), the
    cause, `/retry try again · /model change provider`; a cancel stays
    `StopReason::Cancelled` with no text.
  - The agent gone: `✗ The agent stopped unexpectedly`, then `Restart the
    agent from your editor.` (the ACP-only cause, named in `acp.md`).
  - `Compacted`: relayed as `→ Compacted 42 messages → 6`, an agent message
    chunk, as the TUI's notice; `is_turn_event` and the router change
    together.
  - One-shot: its incomplete and error text uses the same titles; stdout
    still carries only the answer.
  *Accept:*
  - `protocol_tests.rs`: the footer thought follows the answer; each
    problem's text starts with its glyph and `present` title and ends with
    its hints; a `Compacted` event reaches the editor as the notice.
  - `main.rs` one-shot tests: the incomplete and error text start with the
    `present` titles.
  - The TUI's goldens are unchanged.
  *As built* (#126): `agent::present` gained the shared glyphs
  (`glyph::{FAILED, INCOMPLETE, RETRIED, NOTICE}`, which the TUI's `Glyph`
  returns), `Problem::{glyph, redo, text}`, `sentence`, `compacted` and
  `notice`. A `/compact` between turns also sends `Compacted`, which then
  reached the next prompt: ACP relays a `Compacted` only after the turn's
  `Done` (the session layer compacts between `Done` and `TurnIdle`), and
  the headless `/compact` reply uses `present::compacted`. The agent-gone
  row also answers an agent command sent once the agent is gone. ACP's
  command errors read `✗ …` (§9.9) instead of `⚠`. One-shot's incomplete
  error keeps `notice()`'s words after the title (its hints name commands
  one-shot cannot run). `present::sentence` folds the cause's whitespace;
  the TUI's renderer already did, so nothing it draws changed.

### Phase 3. Commands

- [x] **PR 5. One command table.** (M) Spec §10; `acp.md` §10. Touches
  `sdk/agent`, `clients/cli`. No visible change.
  Implemented in a subagent on `fable` (see "How the roadmap runs").
  - `sdk/agent/src/commands.rs`: `pub enum Builtin` with `ALL`, and per
    variant its name, description, usage, aliases, keywords and
    `CommandScope` (the data of `clients/cli/src/slash/catalog.rs`
    `COMMANDS` today, with `/aside` and `/expand` scoped `Tui`).
  - `slash/catalog.rs`: `COMMANDS` is built from `Builtin::ALL`; a match on
    the variant gives each its `BuiltinHandler` and, for `/expand` and
    `/keys`, its keymap shortcut. Every TUI test of the catalog passes
    unchanged.
  - `requires_idle` reads a `waits` flag on the variant (`/mcp`, `/retry`),
    not names (a TUI review leftover).
  *Accept:*
  - `grep -n '"skills"\|"mode"' clients/cli/src/slash/catalog.rs` finds no
    command name (the names live in `sdk/agent`).
  - A test in `sdk/agent` pins every variant's name and aliases unique, and
    `slash/tests.rs` passes unchanged.
  *As built* (#127): implemented by a subagent on `fable`. `Builtin` also
  carries `waits`, `matches` and `for_verb`; the TUI's `BuiltinCommand`
  keeps its fields (derived from the variant at const time) beside a
  `builtin`, so its tests stay unchanged. The session layer's headless
  rows for `/compact`, `/context`, `/clear` and `/status` come from the
  table too; its `/help` row stays for a host with no table of its own
  (ACP answers `/keys`, alias `/help`, itself since PR 6).

- [x] **PR 6. ACP speaks the command table.** (M) Spec §10; `acp.md` §10.
  Touches `clients/acp`, `docs/design/tui.md` §10.
  - `clients/acp/src/commands/catalog.rs`: `ACP_LOCAL_COMMANDS` goes; the
    advertised list is `Builtin::ALL` without `CommandScope::Tui`, then the
    agent's commands (as `merge_command_lists` does).
  - Handlers (`commands/handlers.rs`), by variant: `/mode` (alias
    `/permissions`), `/effort` (alias `/thinking`), `/resume` (aliases
    `/session`, `/sessions`; `list`, `load <id>`, `delete <id>`), `/model`,
    `/profile`, `/settings`, `/keys`, `/status`, `/context`, `/clear`,
    `/compact`, `/retry`, and the integration commands with their current
    output. `--save` on `/mode`, `/effort`, `/profile` saves the default as
    the TUI does (the `Saved as default: …` words from `present`).
  - `/resume delete <id>` asks first through `session/request_permission`
    (`Delete` / `Keep`); a `Keep` or a cancel deletes nothing.
  - `docs/design/tui.md` §10: the sentence "ACP keeps its own
    `/permissions`, `/thinking` and `/session`" goes; the table says the old
    names are aliases in every frontend.
  *Accept:*
  - `protocol_tests.rs`: the advertised commands equal the table minus
    `Tui`, plus the agent's; `/mode auto --save` saves; `/permissions auto`
    still works; `/resume delete <id>` sends a permission request and
    deletes only on `Delete`.
  - `slash/tests.rs`'s ACP scope test passes against the new list.
  *As built* (#128): the setting notices, the profile's "it reads …" tail
  and the delete question moved to `agent::present`, the save flag and
  `Builtin::spec` to `agent::commands`; the TUI uses them too. ACP saved
  the user config straight to `~/.lulu/config.yaml`, so its tests wrote
  the developer's real config: the file is now part of `AcpState::new`'s
  `GlobalConfig` argument (`lulu acp` passes `user_config_path()`, tests
  their own folder). A save waits out a model switch in flight; `/effort
  --save` saves under the provider the agent filed the level under.
  `/resume <id>` alone loads, as the TUI's. The delete question's call is
  settled after the answer. A cancelled confirmation is a keep; the wire
  harness answers by option id, so the cancel itself is not exercised.

### Phase 4. Aside and leftovers

- [x] **PR 7. `/aside` in both clients.** (M) Spec §9.17; `acp.md` §9.17.
  Touches `sdk/agent`, `clients/cli`, `clients/acp`.
  - Move the side agent (`clients/cli/src/aside.rs`: the tool-less agent on
    the stateless path, its prompt, the sanitizer on the answer) into
    `sdk/agent` (`agent::aside`). The TUI's card, keys and live-area rules
    stay in the TUI.
  - ACP: `/aside <question>` (scope `Every` now) answers as one message
    chunk `→ Aside · <question>` followed by the answer, records nothing,
    and ends the prompt `EndTurn`; a failure reads `✗ <reason>`. It never
    enters the session's op queue.
  *Accept:*
  - `protocol_tests.rs`: `/aside why?` against a scripted model answers,
    and the session's transcript is unchanged afterwards.
  - The TUI's aside tests and the `aside` golden pass unchanged.
  *As built* (#129): `sdk/agent` may not depend on a capability, so
  `agent::aside::builder` takes no sanitizer and each client adds it. The
  answering test is end to end in `acp_stdio.rs` (`lulu acp` against the
  loopback fake model, which answers a request offering no tools): the
  wire harness has no model, and a test-only model seam on `AcpState` was
  avoided; `protocol_tests.rs` covers the no-model and empty-question
  paths and that nothing reaches the op queue. A `session/cancel` drops an
  aside in flight (`Cancelled`, no text). `present` holds the aside's
  title, notice and empty-question words for both clients.

- [x] **PR 8. The TUI review's leftovers.** (S) Spec §7, §10. Touches
  `clients/cli`.
  - A running step a text delta pushes out of the active area is printed
    once, settled: the step stays live until its `ToolEnd`, or is printed
    only when it settles (pick the one §7's live area allows; the
    synthetic test in `events/agent_events.rs` then sees one row).
  - A setting changed while a `/resume` load is pending lands on the
    session being loaded, not a freshly reserved id.
  - `/skills <arg>`: the argument names the sheet's row to focus (`reload`
    focuses Reload), or the TUI says the argument is not used; pick the one
    closest to §10 and record it.
  *Accept:* a test for each.
  *As built* (#130): the running step stays live (§7's live area holds
  it): one that text, reasoning or a parallel call pushes out of the
  active block waits in `conversation.running_steps`, its `ToolEnd` prints
  it once, settled, and the turn's end prints one that never settled
  (above the footer). A setting changed during a pending `/resume` names
  the session being loaded only while no turn runs: mid-turn the agent
  defers the load but applies a setting at once, so the setting stays
  with the running session. `/skills <text>` fills the sheet's filter
  rather than focusing a row (a global skill's row is locked and cannot
  take focus; filtering is the sheet's own grammar); `Builtin::Skills`
  keeps no usage hint, since in ACP `/skills` is the skills capability's
  command and forwards its own arguments. Left: a message submitted while
  an idle load is pending runs under the loading session while the TUI
  still names the old one for a setting until the load's reply lands (a
  window of milliseconds).

### Phase 5. Close

- [x] **PR 9. Close the roadmap.** (S)
  - Tick PR 8, write its *As built* note.
  - `README.md`'s ACP section says what an editor now sees (steps with
    meta and diffs, problems, the footer, the command list).
  - Mark this file "finished <date>" at the top and leave it in place for
    the next roadmap to replace.
  - The PR body lists what every row left out, if anything.
  *Accept:* every box above is ticked; `just verify` green on `main`.
  *As built* (#131): as planned, plus the "Left for later" list below,
  and two `GUIDELINES.md` sentences: CI runs on every PR (it said CI
  never runs while the repository is private), and a change to what ACP
  sends updates `docs/design/acp.md`.

### Left for later

What the rows left out or found along the way, for the next roadmap:

- A message submitted while an idle `/resume` load is pending runs under
  the session being loaded, while the TUI names the old one for a setting
  until the load's reply lands (milliseconds; queued messages wait). PR 8.
- `/skills` has no usage hint: in ACP it is the skills capability's
  command with its own arguments, in the TUI its argument fills the
  sheet's filter. PR 8.
- ACP's `/aside` waits for a running turn (an editor sends one prompt at a
  time); its answering test is end to end in `acp_stdio.rs`, since the
  wire harness has no model. PR 7.
- A cancelled `/resume delete` confirmation is a keep, but the wire
  harness answers only by option id, so the cancel itself is not
  exercised; the unknown-value errors of `/mode`, `/effort`, `/profile`
  still say it in each client's own words. PR 6.
- On `session/load` a diff's path is made absolute against the load
  request's folder, not the one the session was saved from. PR 3.
- One-shot's incomplete error keeps `TurnIncomplete::notice`'s words after
  the shared title. PR 4.
- `clients/cli/tests/shared_words.rs` repeats two scan helpers of
  `glyph/tests.rs` (an integration test cannot reach them). PR 1.
- Each client adds the sanitizer to `agent::aside::builder` itself (the
  SDK depends on no capability). PR 7.

## Not in this roadmap

- **Streaming the answer token by token in ACP.** Kept out by the
  decisions table. It needs either message retraction in the ACP schema,
  or a signal from the agent that no draft gate is loaded for the session
  (no capability with a `before_finish` veto), after which ACP could send
  text as it streams.
- A fullscreen TUI mode, side panels or mouse support.
- Changing the model per session (the model is part of the bundle).
- Any release: no tags, no crates.io, no public packages.
