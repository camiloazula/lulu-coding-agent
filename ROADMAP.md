# Roadmap: the TUI review fixes

Finished 2026-10-02: seven PRs merged (#115–#121). Agreed 2026-10-01.
This file is a plan, not a description of the code; `GUIDELINES.md`
remains the authority for how the code works today, and
`docs/design/tui.md` (the spec) for what the TUI draws. Work through it top
to bottom: take the first unchecked PR, do it, tick it, repeat. It is written
so that one agent runs it from the first row to the last with no one to ask.

It replaces the TUI redesign roadmap (finished 2026-10-01, PRs #84–#113);
that text is in git history.

## Why

A full review of the TUI on 2026-10-01 (every section of the spec against
`clients/cli/src`, and `GUIDELINES.md` against the client) found no breakage
(`just verify` green on #113) but 47 points of drift: labels keyed on raw
tool names, titles the spec does not list, a command outside its catalog,
duplicated wording, and a handful of places where the spec and the code say
different things. The TUI is the source of truth for every UI in lulu, and
the next roadmap makes ACP match it, so the TUI is put right first. Every
finding is a line in a PR below; the review itself is not needed.

## The goal, as checks

1. **Labels come from the SDK.** No step, card title or diff row in
   `clients/cli` derives a word from a tool's name string; `ToolIdentity`
   variants and the `ToolStart` label are the only sources. A test fails on
   `starts_with("browser_")`, `"use_skill"` or any other tool-name literal
   outside `ToolIdentity`.
2. **One wording per fact.** The incomplete-turn title, the draft-rejected
   row and `first_line` have one home each, in `sdk/agent`, and the TUI,
   ACP and one-shot read them from there.
3. **Every command is in the catalog.** `slash/catalog.rs` lists `/skills`;
   `slash/dispatch.rs` has no verb special-cased by name.
4. **Every frontend's event match is exhaustive.** No `_ => {}` in the
   `AgentEvent` matches of ACP or one-shot; a new variant fails to compile in
   all three.
5. **The spec and the code agree.** Each sentence the review found in
   disagreement is settled in the table of decisions below and applied; the
   goldens are re-blessed where the drawing changed.
6. **A scrolled sheet says so.** A list with rows above or below the page
   shows it (§9.12 gains the rule).
7. **No dead words.** No unused token, unreachable match arm, dead render
   path, duplicated constant or stale comment named below survives.

## Ground rules

**Workflow**
- `main` is PR-only. One PR per row below, in order. Branch from an
  up-to-date `main`, named `<type>/<short-name>` (`feat/`, `fix/`,
  `refactor/`, `test/`, `docs/`, `chore/`).
- Work in a git worktree under `.claude/worktrees/<short-name>`; never edit,
  pull or switch branches in the main checkout (other sessions use it).
  Refresh `main` with `git fetch origin main:main` from a worktree, never
  with `git pull` in the main checkout.
- The PR title is a conventional commit, for example
  `fix(tui): step labels come from the SDK, never a tool's name`. The body
  links the PR's row here and names the spec sections it touches.
- **Merging:** the agent running this file merges its own PR (squash) with
  `gh pr merge --squash --delete-branch` once every gate passes and the
  review step (below) is done. Then `git fetch origin main:main`, remove the
  worktree, and start the next row from the new `main`.
- After merging: tick the box here and add an *As built* note wherever the
  result differs from the plan (commit it with the next PR; the last PR
  ticks itself).

**Gates.** Every gate runs locally and its result goes in the PR body
(copy the last lines of each). CI may also run on the PR; a red CI check is
real and is fixed before merging.
- `just verify`: must pass before every push.
- `just deny`, `just msrv`.
- `just coverage` (floor 70%, never lowered). It is slow: run it once per
  PR, after the review step.
- `just debt` must not go up.
- **Visual check** for any PR that changes what the TUI draws: run the
  golden screens, read the diff of every changed golden against the spec
  section it draws, and bless them only when the change is the one the row
  asks for (`cargo test -p lulu --all-features -- --ignored
  bless_the_golden_screens`). The PR body lists the goldens that changed and
  why.
- `just dogfood` is not needed for any row here (no run-loop, prompt or
  guard changes).
- After a "remove the fix" mutation check, touch the restored file and
  rebuild before trusting tests that run the `lulu` binary.

**Code rules**
- **Rust only.** No Python, bash or JS added to the repository.
- **Every frontend shows a turn the same way.** A changed `AgentEvent`
  handling lands in the TUI, ACP and one-shot in the same PR, with a test in
  each (`events/agent_events.rs`, `clients/acp/src/protocol_tests.rs`, the
  one-shot tests in `clients/cli/src/main.rs`). PRs 2 and 3 touch shared
  behaviour; they change wording homes, not what an editor sees.
- **The spec, the code and the goldens change together.** A row that
  changes a drawing or a rule edits `docs/design/tui.md` in the same PR,
  citing the section. Code comments cite sections as `design spec §9.6`.
- **`GUIDELINES.md` is at its size budget**
  (`this_repository_injects_its_guidelines`). Any addition is paid for by
  tightening existing text; never raise the budget. When a rule changes,
  `GUIDELINES.md` changes in the same PR.
- **Render tests** use the existing harness (`panels/render_tests.rs`,
  `Frame::for_test`); extend it rather than adding another.
- **Tokens, glyphs, formats, keys** stay where the spec puts them:
  `theme/`, `glyph.rs`, `format.rs`, `keymap.rs`. A new glyph is a
  `Glyph` variant with a meaning; a new separator or format is a `format`
  function; a new key is a `Binding` the keys sheet lists.

**Decisions already made.** Don't reopen these. Where the spec and the code
disagreed, the choice is here; the PR applies it to whichever side was wrong.

| Decision | Applied in |
|---|---|
| Inline viewport, one temporary full-screen detail view; letters filter, `ctrl+` acts; `esc` never clears the input; canonical command names; `bypass` stays in the Shift+Tab cycle; nothing is released | earlier roadmaps |
| A rejected draft may take back what it printed: §2 gains "or to take back a rejected draft (§9.8)" as the one reflow outside a resize. The code keeps `reflow.schedule(None)` | PR 1 |
| `  ·  ` between the status line's facts and the welcome's header facts, as the mockups show; ` · ` between facts inside a row (meta, footer, notices). §8 says so | PR 1 |
| §7's shrink order names the aside card between the queue and the live line, as the code does | PR 1 |
| `/mode cycle` stays (it is Shift+Tab's command) and §10 lists it | PR 1 |
| Under a sheet the empty input shows no placeholder (typing goes to the sheet); §9.1 says so | PR 1 |
| `ctrl+k` opens the palette from the input only; §6.1 moves it from "everywhere" to the input's list | PR 1 |
| `←→` switch tabs from any level but a field or a confirmation; §10 says so | PR 1 |
| A one-row hunk header reads `⋯ fn name · line 38`; §9.7 says so | PR 1 |
| The agent gone is a problem state: `✗ The agent stopped unexpectedly` (err, bold) · cause · `/exit`; §9.10 gains the row, the code keeps its words | PR 1, PR 3 |
| The live line says `Working` only; `Finalizing` goes | PR 5 |
| `↳` is a `Glyph` (`Queued`, hint): a queued message is `↳ <text>`, the overflow row `… N more`; §5 and §7 say so, no colon anywhere | PR 5 |
| `ctrl+l` clears the screen and nothing else: the typed text and attachments stay | PR 4 |
| `ctrl+l` is bound to `ctrl+l` only; `cmd+k` and `meta+k` go | PR 4 |
| `ctrl+a` and `ctrl+e` stay in the input as caret moves (typing keys, not actions); §6.1 lists them under "In the input only" and the keys sheet lists them in its Input group | PR 4 |
| `/keys` names `?` as its shortcut, as `/expand` names `ctrl+o` | PR 4 |
| `Fetch a page?` and `Use the browser?` go; those calls ask in the step's own words (`Fetch docs.rs/…?`, `Browse …?`) | PR 2 |
| `use_skill` becomes `ToolIdentity::UseSkill` (display `Use` + `{name} skill`); the skills tool declares `canonical`. No browser variant: browser calls carry their declared labels and need no TUI logic | PR 2 |
| The TUI and one-shot reserve session ids through `AgentOp::ReserveSessionId`, like ACP; `SessionSaved` with a different id is a warning, never a move | PR 3 |
| "Labels stop at 32 cells" means the label column; a longer label overflows it. §9.12 says so and `MAX_LABEL` is the one 32 | PR 6 |
| A scrolled sheet list shows `… N above` as its first row and `… N more` as its last (hint, the `… N more lines` idiom); the focused row stays on screen; the list never shows fewer than three real rows | PR 6 |

**When something is not covered here or in the spec:** do not stop. Pick
the option closest to the spec's principles (§3: one column, detail on
demand, one sheet, one key grammar, one glyph one meaning, state stays
visible), the smaller change, and the one that keeps every frontend the
same. Write the choice and the reason in the PR body and in an *As built*
note on the row. If a gate can only go green by lowering a bar (coverage,
a lint, `debt`, deleting or weakening a test, raising the guide budget),
leave that one change out, finish the rest of the row, and record in the
*As built* note what was left out and why. If ratatui or the terminal
cannot draw what a row asks, draw the nearest thing it can and record it.
Never leave a row half-merged: a PR is merged whole or closed with its
reason on the row.

## How the roadmap runs

One agent, one PR at a time, in a fresh worktree per PR.

| Step | What |
|---|---|
| 1 | Read this file, `GUIDELINES.md`, and the spec sections the row names. `git fetch origin main:main`; `git worktree add .claude/worktrees/<short-name> -b <type>/<short-name> main`. Record `just debt`. |
| 2 | Build the row with its tests. Tick every *Accept* line against the code before moving on. |
| 3 | Run `just verify`, `just deny`, `just msrv`, the visual check, `just debt`. Fix until green. |
| 4 | Review: read the whole diff once more against the row, the spec sections and `GUIDELINES.md`, as a reviewer would (correctness, the key grammar, tokens only, tests that really check the behaviour, no bar lowered, every frontend the same). Fix what the review finds; rerun step 3. At most two rounds, then record what is still open in the PR body and go on. |
| 5 | `just coverage`. Push, open the PR with the gate results (`gh pr create`), merge it (`gh pr merge --squash --delete-branch`), `git fetch origin main:main`, remove the worktree, tick the row (in the next PR). |

Models: the session runs on whatever model it was started with and never
changes it. Step 4 (the review) runs in a subagent on `fable`, given the
diff, the row, the spec sections and `GUIDELINES.md`, and returns findings
the session applies; PR 6's implementation (step 2) also runs in a subagent
on `fable`, in the row's worktree, with the session running the gates. If
that model is not available, do the step in the session and say so in the
PR body.

Context rules: state between PRs lives only in `main`, this file and the
PRs. Each row says everything it needs; nothing refers to the review.

## Phases and PRs

Size: S under a day, M a few days, each including tests. All paths are
under `clients/cli/src/` unless they say otherwise. Line numbers are as of
#113 (448b60b); find the code by the names if they have moved.

### Phase 1. Words first

- [x] **PR 1. The spec says what the code does, where the code is right.**
  (S) `docs/design/tui.md` §2, §6.1, §7, §8, §9.1, §9.7, §9.10, §10, §11;
  `README.md`. Docs only, no code.
  - §2: after "never redrawn except by the reflow on resize", add "or to
    take back a rejected draft (§9.8)". §9.8: "A rejected draft never
    prints" becomes "A rejected draft is never left on screen: what it
    printed is taken back by a reflow and it becomes a `↻` row".
  - §8 Separators: "` · ` between facts inside a row (meta, footer,
    notices); `  ·  ` between the status line's facts, the welcome's
    header facts and key hints".
  - §7 Heights, the live-area shrink order: insert "the aside card's
    answer rows" after "blank rows" and before "queued messages"
    (the order `tui/mod.rs` `shrink_order` implements and
    `tui/tests.rs` pins: Live, List, Hint, blanks, Aside, Queue,
    Working, Input, List, Question). Make the `shrink_order` doc comment
    (`tui/mod.rs:163-172`) say the same; that one comment edit is allowed
    here.
  - §10: `/mode [default|auto|bypass|cycle] [--save]`; "`←→` switch them
    from any level but a field or a confirmation".
  - §9.1: after the disabled state, "Under a sheet the empty input shows
    no placeholder: typing goes to the sheet".
  - §6.1: remove `ctrl+k` from the "everywhere" table and add it to the
    "In the input only" sentence as "`ctrl+k` (the palette)". Keep the
    keys-sheet sentence in §6.3 ("The app keys … are listed on the keys
    sheet").
  - §9.7: "A hunk not starting at line 1 has a header in hint: `⋯ fn name
    · lines 38–43` (`line 38` for one row) …".
  - §9.10 table: a new row `Agent stopped | ✗ The agent stopped
    unexpectedly (err, bold) · cause · /exit` (the words
    `events/agent_events.rs:272-274` already uses; PR 3 adds the key).
  - §11 and the status line at the top: "Status: implemented (the TUI
    redesign, PRs #84–#113, 2026-09/10; this roadmap's fixes follow)".
    Remove "`ROADMAP.md` PRs 1–17" (that file is now this one).
  - `README.md` TUI table (lines ~120–141): add `/aside <question>`,
    `/expand`, `ctrl+o expand`, `ctrl+k palette`, with the spec's words.
  *Accept:*
  - `grep -n "Finalizing\|ROADMAP.md PRs" docs/design/tui.md` finds
    nothing; each sentence above is present.
  - `just verify` green (the guide-budget test and the spec-citing tests
    still pass: no section was renumbered).
  *As built* (#115): §7 follows the decisions table and the code, not
  this row's parenthetical: queued messages, then the aside card's answer
  rows, then the live line (`shrink_order` pushes `Queue, Aside, Working`).
  §11 cites the deleted mockups as "before #100". The `keymap.rs` comment
  above `PALETTE` ("the palette on everything") is left for PR 4, as this
  row allowed only the `shrink_order` comment.

### Phase 2. Labels from the SDK

- [x] **PR 2. Step and card words come from the tool's declaration.** (M)
  Spec §9.6, §9.11; `GUIDELINES.md` ("Provider/tool identity variants are
  canonical"). Touches `sdk/capabilities-core`, `sdk/agent`,
  `capabilities/skills`, `clients/cli`.
  - `sdk/capabilities-core/src/tool_identity.rs`: add `UseSkill` (parses
    `use_skill`; display `("Use", ToolTarget::Text("{name} skill"))`; not
    gathering, not a write). `capabilities/skills/src/use_skill.rs:76`
    declares `#[tool(canonical)]` (or whatever form the macro takes for a
    canonical tool; see `sdk/tool-macro/src/lib.rs`) and drops its own
    `verb = "Use"`.
  - `sdk/agent/src/runtime/incomplete.rs`: add `TurnIncomplete::title(&self)
    -> &'static str` returning `Stopped before finishing` or, when
    `recovery_spent`, `Stopped again before finishing`; `notice` and
    `give_up_notice` build on it. Add `agent::first_line(&str) -> &str`
    (one home; move the body of `ui_text.rs:36-41` there and make the TUI
    and `clients/acp/src/turn.rs:640-645` call it).
  - `turn/step.rs:41-68` `Verb`: keep `Run`, `Edit`, `Create` (the card
    titles and the diff row need the verb class); derive them only from
    `ToolIdentity` variants and `LOCAL_RUN`; delete `Fetch`, `Browse`,
    `word()` and the `starts_with("browser_")` arm.
  - `app/question.rs:176-196`: titles are `Run a command?`, `Edit a
    file?`, `Create a file?`, `Use a skill?` (on `ToolIdentity::UseSkill`),
    else `format!("{}?", self.label.text())`. Delete `SKILL_TOOL` (`:264`)
    and the `Fetch a page?` / `Use the browser?` arms; update
    `app/question/tests.rs:57-58` to expect the step's words.
  - `turn/render/tool.rs:45`: key the skill case on `ToolIdentity::parse`.
  - `turn/render/tool.rs:94-98` and `:202-205`: the diff step row prints
    the `ToolStart` label's verb and target (`label.verb`, `label.text()`),
    not `diff.verb.word()` / `diff.path`; `turn/diff_render.rs` keeps
    `path` for the diff body only.
  - `turn/render/problem.rs:36-40`: the title is
    `ending.title()`. One-shot (`main.rs` ~`:859-879`) and ACP
    (`clients/acp/src/turn.rs:139-163`) already use `notice()`; add a test
    in each that the words start with `title()`.
  - `turn/render/tool.rs:28-40` `approval_summary`: fix the doc (the
    question card, §9.11) and delete the dead `Bash` arm (its only caller,
    `app/question.rs:269-278`, never reaches it for `bash`).
  - `events/submit.rs:80`: `LOCAL_RUN`, not `"run"`.
  - One workspace root: the card (`tui/question.rs:264`) and the step row
    (`turn/step.rs:97-108`) shorten paths against the same root
    (`app.composer.fp_root`); `current_dir()` is read once at start, never
    per render.
  *Accept:*
  - A test in `turn/step/tests.rs` (or `tests/architecture.rs`) scans
    `clients/cli/src` production code for `"use_skill"`, `"browser_"`,
    `"web_fetch"`, `"text_search"` and every other `ToolIdentity` name as a
    string literal, and fails on any (allow-list: `LOCAL_RUN`'s own
    definition).
  - `app/question/tests.rs`: `web_fetch` asks `Fetch <host/path>?`, a
    browser call asks with its declared label, `use_skill` asks
    `Use a skill?`.
  - A render test: an `edit` step row equals the `ToolStart` label's words
    (change the label in the test's `ToolStart` and the row follows).
  - `events/agent_events.rs`, `clients/acp/src/protocol_tests.rs`,
    `main.rs` tests: the incomplete title is `TurnIncomplete::title()` in
    each frontend.
  - Goldens unchanged except where a card title was `Fetch a page?`.
  *As built* (#116): no golden changed (none had `Fetch a page?`).
  - A `write` that replaced a file reads `Edit` on its diff row, from
    `ToolIdentity::Edit`'s display, so §9.7 and the card's `Edit a file?`
    stay true. §9.7 says so.
  - The one workspace root is a `OnceLock` in `turn/step.rs`, installed at
    start from `fp_root`, rather than a root threaded through roughly 40
    render call sites.
  - `agent::first_line` lives in `runtime/incomplete.rs`, so the runtime
    never imports the session layer.
  - `SessionRule` keys the skill-trust rule on `UseSkill`, and the trust
    prompt carries `name` so its label reads `Use <name> skill`.
  - The literal scan allows `LOCAL_RUN`'s definition plus three other
    senses of the same words, each pinned to its line: the keymap's `edit`
    and `run` actions and the highlighter's `bash` language.

### Phase 3. Events and sessions

- [x] **PR 3. Every event lands the same way, and the session id is the
  frontend's.** (M) Spec §9.6, §9.10; `GUIDELINES.md` ("A frontend owns
  which session it is talking to", "Every frontend shows a turn the same
  way"). Touches `clients/cli`, `clients/acp`.
  - `events/agent_events.rs:112-129`: a `ToolEnd` whose block has already
    left the active area keeps its name and label. Keep a per-turn map
    `call_id → (name, label, started_at)` filled on `ToolStart` (it
    replaces the single `app.turn.tool_started_at` Option at `:75,:92`),
    so the synthesised `ToolCall` block carries them; never
    `String::new()`.
  - `app/state/session.rs:30-35` and `main.rs:749-751`: reserve the id
    with `AgentOp::ReserveSessionId` (see `clients/acp/src/commands/
    catalog.rs:81-122` for the reply handling), not
    `memory.reserve_session_id`. The TUI waits for the reply before its
    first `Chat`, as ACP does at `session/new`.
  - `events/agent_events.rs:207-209` `SessionSaved`: if the id differs from
    `app.session_id`, `tracing::warn!` and keep the TUI's; never assign.
  - `clients/acp/src/turn.rs:279` and `:598`, `main.rs:915`: replace
    `_ => {}` with every remaining variant named, each with its no-op (and
    a one-line reason). Add a test in `clients/acp/src/tests.rs` and in
    `main.rs` that iterates a sample of every `AgentEvent` variant through
    the handler without panicking (the point is the compile error on a new
    variant; the test documents it).
  - `events/agent_events.rs:272-274`: the agent-gone block renders as the
    §9.10 row from PR 1 (`✗ The agent stopped unexpectedly` · cause ·
    `/exit`); give `turn/render/problem.rs` a `render_agent_gone` (or a
    variant of `render_error` with the `/exit` key), and a render test.
  - `turn/render/problem.rs:65`: delete the unreachable
    `AgentErrorSource::Cancel` arm (`events/agent_events.rs:171-178` always
    makes a `Cancelled` block); make the type say so (an enum without the
    arm, or an `unreachable!` is not allowed: restructure instead).
  - The `states` golden: `panels/render_tests/transcript_tests.rs:314`
    builds the notice `Saved as default: effort high`; the TUI prints
    `… for openai` (`slash/permissions.rs:110`). Build the test's block
    through the same function the command uses, re-bless `states.txt`.
  - Stale comments, fix the words: `events/agent_events.rs:222-224`
    ("y/n overlay" → the question card §9.11); `app/state/stream.rs:42-43`
    (`drain_streaming_lines` → `collect_streaming_lines`);
    `scrollback/mod.rs:379-383` ("stream line-by-line as before" vs the
    code below it); `turn/mod.rs:65-68` (`Text` doc: the peel is
    block-boundary based); `turn/mod.rs:94-95` ("dim" → `hint`).
  *Accept:*
  - A test: `ToolStart` → `TextDelta` (opens a text block) → `ToolEnd`
    yields a step row with the tool's verb, never a blank one.
  - A test: the TUI's first turn sends `ReserveSessionId` before `Chat`,
    and a `SessionSaved` with another id leaves `app.session_id` as it was.
  - `grep -n "_ => {}" clients/acp/src/turn.rs clients/cli/src/main.rs`
    finds nothing in an `AgentEvent` match.
  - `states.txt` carries `→ Saved as default: effort high for openai`.
  *As built* (#117): only line 18 of `states.txt` changed.
  - A `ToolEnd` with no recorded start is logged and dropped: it has no
    words.
  - The TUI asks for no reservation while a turn streams, since the agent
    answers `ReserveSessionId` only when idle. Submit and dispatch reserve
    before `start_stream`.
  - Tests that submit a first turn use `app::state::answering_agent`.
  - `TurnBlock::Failed` carries a TUI `Failure { Run, Session }`.
  - The every-variant tests are `acp/src/tests.rs` (through the real
    router) and `main.rs` (the one-shot drain).
  - Follow-ups, not in this roadmap: a running step pushed out by a text
    delta prints a `⠋` row before its settled one (today's runtime never
    does that), and a setting changed before the first message reserves
    an id with no turn.

### Phase 4. Commands and keys

- [x] **PR 4. Every command in the catalog, every key on its row.** (M)
  Spec §6.1, §6.3, §9.13, §10. Touches `clients/cli`.
  - `slash/catalog.rs`: add `skills` (opens the Skills sheet; description
    from §10 "Skills sheet (trust a project skill, reload)"; scope: the
    same as `/mcp` and the other sheet commands). `slash/dispatch.rs:41-44`
    loses its special case; the catalog's builtin wins over the skills
    capability's agent command of the same name in the TUI (ACP keeps the
    agent's, as today; `slash/tests.rs:119-147` keeps passing).
    `slash/catalog.rs:361-365` `requires_idle`: a builtin never waits
    (only `mcp`, `retry` and true agent verbs do), so `/skills` opens
    mid-turn like every sheet.
  - `events/keys.rs:229-236` `ClearScreen`: clears the screen only; the
    input buffer, caret, attachments, history index and picker state are
    untouched (§6.1 "Clear the screen"; `ctrl+u` clears the input).
  - `keymap.rs:364-371` `CLEAR_SCREEN`: `ctrl+l` only.
  - `keymap.rs:326-348`: `ctrl+a` / `ctrl+e` stay as typing keys; the
    keys sheet (`panels/keys.rs`) lists them in its Input group as
    `ctrl+a start of line · ctrl+e end of line`; §6.1 "In the input only"
    gains them.
  - `keymap.rs:494`: name the `?` binding (`KEYS_SHEET`, like `DETAIL` at
    `:362`); `slash/catalog.rs:251` `/keys` gets `.shortcut(KEYS_SHEET)`;
    the palette row reads `… · ? · alias: /help`; update
    `slash/tests.rs:176-180` (two commands carry a shortcut).
  - `panels/palette.rs:79-89`: an alias match ranks `ASIDE`
    (`found.rank.max(ASIDE)`), below any name match (§9.13 order); extend
    the test so a name's letters-apart match leads an alias's starts-with
    match.
  - `events/keys.rs:142-154` `question_esc`: remove the unreachable
    `Escape::Detail`, `Aside`, `Stop`, `Nothing` arms (the detail keymap
    wins before any question; an approval closes the view) by narrowing
    the type or the match; no `unreachable!`.
  - `events/keys/keymap_tests.rs:583-855` `states()`: add states with an
    aside card open (thinking, answered, failed; with and without typed
    text), with `turn.redo` set (`Resume`, `TryAgain`), and a file picker
    with a step, so the §6.3 walker covers `enter keep`, `esc dismiss`,
    `enter resume`, `enter try again`.
  - `panels/sheet.rs:505-525` `KEYS` and `panels/keys/tests.rs`: pin both
    directions (every `KEYS` entry is emitted by some sheet state, and
    `every_sheet_state()` builds a sheet with `details` and one with
    `edits_details`).
  - Hand-written separators: `app/aside.rs:84` (`Aside · q`),
    `panels/palette.rs:81` (` · /alias`), `panels/sheet.rs:213`
    (`in use · x`) use `format::FACT_SEPARATOR` (§8 "one formatter each").
  - Spec: §6.1 (ctrl+a/e), §10 (`/keys` row names `?` as its shortcut
    beside the alias) as above.
  *Accept:*
  - `slash/tests.rs`: `/skills` is a catalog entry, is grouped under
    Commands on the keys sheet, and is not `requires_idle`.
  - `events/keys/tests.rs`: `ctrl+l` with text and an attachment leaves
    both in place; the hint row afterwards still offers `enter send`.
  - `keymap/tests.rs`: `ctrl+l`'s label is `ctrl+l`; `cmd+k` and `meta+k`
    resolve to nothing.
  - `panels/palette/tests.rs`: for the query `ks`, `/keys` (letters apart
    in the name) ranks above a command whose alias starts with `ks`.
  - The walker test passes with the new states and no exemption added.
  - `palette.txt` golden: `/keys` row shows `?`; `/mode` row unchanged.
  *As built* (#118):
  - The `palette.txt` Accept line cannot hold: that golden draws the
    palette over `/mo`, where `/keys` is not listed. No golden changed.
    The `?` in `/keys`'s row (`Every key and command · ? · alias: /help`)
    is pinned in `slash/tests.rs` and `panels/keys/tests.rs` instead.
  - `/skills <arg>` opens the sheet and asks the agent nothing, so a
    builtin never waits on a deferred op. Its description reads "Agent
    Skills: trust a project skill, reload", in its siblings' shape.
  - The caret keys are one list, `keymap::CARET_KEYS`.
  - The walker's snapshot now includes the aside card.
  - Sheet `KEYS` is pinned both ways. The reverse check caught `tab
    complete` being offered by no state; a completing row was added.
  - The `PALETTE` comment that PR 1 deferred is fixed here.

### Phase 5. Chrome and glyphs

- [x] **PR 5. The live area's words and the terminal's cursor.** (M) Spec
  §4 Cursor, §5, §7, §9.3. Touches `clients/cli`.
  - `tui/mod.rs:475-479`: the live line label is `Working` always; delete
    `Finalizing` and the comment above it (`turn_output_done` may stay for
    the queue's idle boundary).
  - `glyph.rs`: add `Glyph::Queued` (`↳`, hint, "a queued message");
    `tui/mod.rs:671` draws `↳ <text>` (no `queued:`), `:683` draws
    `… N more` in hint. Add `⌕` to `glyph/tests.rs:136` `RETIRED` (seven
    symbols, as §5 lists). `glyph.rs:124` `Glyph::marker` returns
    `SPINNER[0]` through one definition, no second literal.
  - Spec §5 table: a `↳` row (hint, "A queued message"); §7 item 6 reads
    "Queued messages: `↳ …`, then `… N more`".
  - `runtime/terminal/lifecycle.rs:146-163` and `runtime/terminal/
    mod.rs:121-130`: the cursor restore (DECSCUSR 0, OSC 112) is sent only
    when the set was (stdout a terminal), and once: `teardown` records
    that it restored and `Drop` skips it then. The signal and panic paths
    keep their own send (they may run without `teardown`). Delete the
    "(C7)" tag at `lifecycle.rs:169`.
  - `theme/mod.rs:82`, `theme/palette.rs:77,111`: delete the `info` token
    (no reader); update `Token::ALL` and the spec's §4 table.
  - `theme/tests.rs:63`: the scan also fails on a named `Color::` variant
    (`Color::Red` …) in production code; add a test that no production
    style uses `Modifier::DIM`, `SLOW_BLINK`, `RAPID_BLINK` or `REVERSED`
    (§4 "Never DIM, blink or reverse video"); `CROSSED_OUT` for
    strikethrough (`markdown/renderer.rs:418`) is allowed and §4 says so
    ("strikethrough for `~~text~~`").
  - One gutter: a `format::GUTTER` (or `tui::GUTTER`) of 2 replaces
    `tui/status.rs:23`, `runtime/welcome.rs:44`, the `+ 2` / `- 4` /
    `"  "` at `tui/mod.rs:559,616,646,662` and `turn/render.rs`
    `HORIZ_MARGIN` where they mean the content column.
  - `runtime/welcome.rs:398` `setting`: drop the always-empty `after`
    parameter; `:144-171` the prompt-mark box is built from `MARK_WIDTH`
    (`"╭" + "─".repeat(MARK_WIDTH - 2) + "╮"`), not hand-counted literals.
  - `runtime/terminal/scroll.rs:57,79,97`: the `#[cfg(windows)]` `panic!`s
    get `#[allow(clippy::panic, reason = "…")]` or become `Err`.
  - `tui/screenshots/mod.rs:71`: use `glyph::SPINNER`, not a copy.
  - Stale comments: `tui/mod.rs:508-511,654` ("dim" → hint);
    `panels/render_tests/welcome_tests.rs:1` (the mockups are gone; cite
    §9.16); `file_picker.rs:1-2,29-30,58-60` (no "legacy walker",
    "relPath": the walk is `workspace_fs::walk_nofollow`);
    `app/state/effort.rs:9`, `permission.rs:7`, `profile.rs:10` ("`s` in
    the picker" → `ctrl+s`).
  *Accept:*
  - `runtime/terminal/tests.rs`: with stdout not a terminal, `teardown`
    writes no DECSCUSR/OSC 112; with a terminal, the restore sequence
    appears exactly once across `teardown` + `Drop`.
  - `glyph/tests.rs`: `↳` outside `glyph.rs` fails the literal scan;
    `RETIRED` has seven entries.
  - `tui/tests.rs`: the live line never reads `Finalizing`.
  - The `working` golden shows `↳ <text>` for the queued message (if the
    screen has one; else a render test in `tui/tests.rs` does).
  - `theme/tests.rs`: a `Color::Red` planted in a temp copy of a production
    file fails the scan (test the scanner on a string, not the tree).
  *As built* (#119): no golden changed.
  - `turn_output_done` is gone too: nothing in production read it.
  - `Glyph::marker` is built from `as_str`, so each symbol has one literal.
  - The Working-only and the queued-row render tests live in
    `panels/render_tests.rs`, the render harness. No golden draws a queued
    message.
  - `format::GUTTER` replaces the listed sites only.
  - The cursor counts as given back only after its write succeeds.
  - Both theme scans exempt test files alike.

### Phase 6. The sheet

- [x] **PR 6. A scrolled sheet says so; one 32; dead paths go.** (M) Spec
  §9.12, §11. Touches `clients/cli`.
  - `panels/sheet/render.rs:424-450`: when `offset > 0` the first page
    row is `… N above` (hint) and when rows remain below the page the last
    is `… N more` (hint), counting real rows (not gaps or headings); the
    focused row stays on screen (adjust `scroll_offset` for the two cue
    rows); a page never shows fewer than three real rows (drop the cues
    before the rows when short). The cue rows are not focusable.
  - Spec §9.12: after "The list asks for at most 12 rows and scrolls with
    the focused row on screen", add "A scrolled list says so: `… N above`
    as its first row and `… N more` as its last, in hint"; §11: the
    `settings` screen "Shows … a scrolled list with its cues".
  - `MAX_LABEL`: export the one 32 from `panels/sheet` (or `format`) and
    make `panels/session.rs:15` `TITLE_WIDTH` and `panels/palette.rs:107`
    use it; §9.12 reads "The label column is at most 32 cells; a longer
    label overflows it".
  - `panels/telemetry.rs:26-31` and `panels/browser.rs:28`: the `LABELS`
    arrays become labels on the row-id constants (one definition per row,
    keyed by the id), and `panels/render_tests.rs:611-613` reads them
    from there.
  - `turn/render.rs:291-334` `system_text_is_markdown` /
    `contains_markdown_table` and their tests (`turn/render/
    tests.rs:511-525`): delete (no `TurnBlock::System` producer emits
    markdown; §9.9 "one line in muted").
  - `clients/cli/tests/architecture.rs`: pin "`sessions` is a dependency
    of `capability-memory` only" (GUIDELINES: "nothing else may use it").
  - `panels/sheet.rs:846`: `←→` are not bound while confirming; add the
    sentence to the keymap test that pins the confirmation row (§10, PR 1).
  *Accept:*
  - `panels/sheet/tests.rs` + a render test: a 31-row list at page 12
    with the focus on row 20 draws `… N above`, eleven rows, `… N more`,
    with the right counts; focus on row 1 draws no `above` cue; a
    five-row terminal shows three rows and no cues.
  - `settings.txt`, `model.txt` and any other golden whose list scrolls
    are re-blessed with the cues, and nothing else in them changed.
  - `grep -rn "32" clients/cli/src/panels/session.rs` finds no literal.
  - `architecture.rs` fails if a crate other than `capability-memory`
    depends on `sessions` (test on a synthetic manifest set, as the other
    rules there do).
  *As built* (#120), implemented by a subagent on `fable`:
  - "Eleven rows" is the 12-row page less the one cue an end needs; a
    page in the middle shows ten.
  - A literal five-row terminal leaves the sheet one row, so that Accept
    line is read as a three-row list page, which drops its cues. A
    one-row page shows the focused row alone.
  - In the capped `settings` and `form` goldens the `… N above` cue
    takes the page's first row: `settings.txt` loses its ` Tools`
    heading row, `form.txt` a `● stdio` row. Nothing else changed.
  - `format::more` and `format::above` are the cue formats; the queue's
    overflow uses `more`.
  - The palette's session titles are cut at `MAX_LABEL` too, not 40.
  - Row ids are `RowId { id, label }` consts.

### Phase 7. Close

- [x] **PR 7. Close the roadmap.** (S)
  - Tick PR 6, write its *As built* note.
  - `just screenshots` (no model needed): regenerate `docs/tour.gif` and
    `docs/screenshots/*.png` through the compositor, commit them.
  - Mark this file "finished <date>" at the top, as the previous roadmap
    did, and leave it in place for the ACP parity roadmap to replace.
  - The PR body summarises what every row left out, if anything, so the
    ACP parity roadmap can pick it up.
  *Accept:* every box above is ticked; `just verify` green on `main`.
  *As built* (#121): `just screenshots` regenerated `docs/tour.gif` and
  `docs/screenshots/panel.png`; the Model sheet now shows its `… 2 above`
  cue. `session.png` is unchanged. What the rows left out is listed under
  "Left for later" below.

## After this roadmap

The ACP parity roadmap (not written yet) makes `clients/acp` show a turn
exactly as the TUI does: deny cancels the turn and the option labels match
§9.11; tool updates carry the step meta (`112 lines · 12ms`, `exit 101`)
and edits use `ToolCallContent::Diff`; the turn footer; `✗`/`▲` problem
titles with the `/retry` and `/model` hints; `Compacted` relayed; the
command list derived from one shared builtin table with the `Tui` scope
marker applied at runtime, `/effort` `/mode` `/resume` `/keys`
`/settings` accepted, `--save` honoured, `/session delete` confirming; and
`/aside` on the SDK's stateless path moved to `sdk/agent` so both clients
can offer it. It starts from the `main` this roadmap leaves.

### Left for later

What the rows left out or found along the way, for the next roadmap to
pick up:

- A running step pushed out of the active area by a text delta prints a
  `⠋` row and, later, its settled row. Today's runtime never sends
  `ToolStart → TextDelta → ToolEnd`; the fix belongs to the active area
  (§7). Found in PR 3.
- Changing a setting (`shift+tab`, `/effort`, `/profile`) before the
  first message reserves a session id with no turn yet. During a pending
  `/resume` load, that setting lands on the fresh id. Found in PR 3.
- `/skills <arg>` in the TUI opens the sheet and ignores the argument; the
  skills capability's `list` and `reload` stay reachable from ACP and the
  sheet. Chosen in PR 4.
- PR 4's `palette.txt` Accept line and PR 6's "five-row terminal" line
  could not hold as written (see their *As built* notes).
- `requires_idle` still names `mcp` and `retry` by string
  (`slash/catalog.rs`); a flag on `BuiltinCommand` would make the catalog
  say which commands wait.

## Not in this roadmap

- Anything ACP-only (above).
- A fullscreen mode, side panels or mouse support.
- Changing the model per session (the model is part of the bundle).
- Any release: no tags, no crates.io, no public packages.
