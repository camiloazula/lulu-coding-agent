# Roadmap: the TUI redesign

Agreed 2026-09-28. This file is a plan, not a description of the code;
`GUIDELINES.md` remains the authority for how the code works today. Work
through it top to bottom: take the first unchecked PR, do it, tick it, repeat.

It replaces the 2026-09 roadmap (finished on 2026-09-27, PRs #61–#82); that
text is in git history.

**What to build is in `design/tui/`:**

| File | Use it for |
|---|---|
| `design/tui/SPEC.md` | The rules: model, tokens, glyphs, keys, layout, components, formats, commands |
| `design/tui/tokens.json` | Every colour, dark and light, 24-bit and 256-colour |
| `design/tui/mockups/index.html` | What each screen looks like, dark and light (open in a browser) |

PR 17 moved what became true into `docs/design/tui.md` and deleted
`design/tui/`; the spec, the tokens and the mockups are in git history.

Read `SPEC.md` in full before the first PR. Each PR below names the spec
sections it builds. When the spec and a mockup disagree, the spec wins; when
the spec and the code's constraints disagree, stop and ask.

## The goal, as checks

1. **Tokens.** No colour is constructed outside the theme module; a test fails
   if one is. Dark and light, 24-bit and 256-colour, and `NO_COLOR` all work.
2. **One grammar.** Every screen accepts the keys of SPEC §6 and nothing
   contradicts them; every hint row is generated from the keymap; `esc`
   never clears the input.
3. **One sheet.** Every panel of today is a `Sheet`; `clients/cli/src/panels/chrome/`
   and the per-panel edit buffers are gone.
4. **Status always visible.** The status line renders with any sheet,
   palette, picker or question open.
5. **Transcript.** Messages, steps, diffs, notices and problem states follow
   SPEC §9 exactly; slash results are notices, never tool rows.
6. **Screens match.** A render test draws each mockup screen at its size in
   dark and light, and `just screenshots` regenerates the README visuals in
   the new design.
7. **Handover.** The rules that became true are in `GUIDELINES.md` (within
   its size budget) and `docs/`, and `design/tui/` is deleted.

## Ground rules

**Workflow**
- `main` is PR-only. One PR per row below, in order. Branch from an
  up-to-date `main`, named `<type>/<short-name>` (`feat/`, `fix/`,
  `refactor/`, `test/`, `docs/`, `chore/`).
- The PR title is a conventional commit, for example
  `feat(tui): theme tokens from the design spec`. The body links the PR's
  row here and says which SPEC sections it builds.
- **Merging:** the main session merges each PR (squash) once every gate passes
  and an independent reviewer approves. Sub-agents are blocked from merging
  by the auto-mode classifier, so a workflow run opens the PR and stops.
- After merging: tick the box here and add an *As built* note wherever the
  result differs from the plan (commit it with the next PR).

**Gates.** GitHub CI does not run while the repo is private (see "Verify
locally" in `GUIDELINES.md`). Every gate runs locally and its result goes in
the PR body:
- `just verify`: must pass before every push.
- `just deny`, `just coverage` (floor 70%, never lowered), `just msrv`.
- `just debt` must not go up.
- **Visual check** for any PR that changes what the TUI draws: the render
  tests for the screens it touches, and a note in the PR comparing the result
  with the mockup (what matches, what differs and why).
- `just dogfood` only for PRs that touch the run loop, prompts or guards
  (none planned here except PR 14). It runs in a throwaway copy with
  `--permission-mode default`; the local model server on `localhost:8000`
  must be up, or stop and say so.
- After a "remove the fix" mutation check, touch the restored file and
  rebuild before trusting tests that run the `lulu` binary (a stale
  `target/debug/lulu` is not replaced otherwise).

**Code rules**
- **Rust only.** No Python, bash or JS added to the repository.
- **Every frontend shows a turn the same way.** A new or changed `AgentEvent`
  lands in the TUI, ACP and one-shot in the same PR, with a test in each.
  This redesign is mostly TUI-only; PRs 13 and 14 touch shared behaviour.
- **`GUIDELINES.md` is at its size budget** (`this_repository_injects_its_guidelines`).
  Any addition is paid for by tightening existing text; never raise the budget.
- **Render tests** use the existing harness (`panels/render_tests.rs`,
  `Frame::for_test`); extend it rather than adding another.
- **When a rule changes, `GUIDELINES.md` changes in the same PR.**

**Decisions already made.** Don't reopen these:

| Decision | Where |
|---|---|
| Inline viewport, not fullscreen; one temporary full-screen detail view on `ctrl+o` | SPEC §2 |
| Lulu orange stays the accent (`#FF7033` dark, `#B63C0A` light) | SPEC §4 |
| Diff tints are derived from `ok` and `err`; code keeps syntax colours; optional colour-blind palette | SPEC §4, §9.7 |
| One `Sheet` for every setting, picker and list; one `/settings` with tabs; old commands jump to their tab | SPEC §9.12, §10 |
| Letters filter, sheet actions use `ctrl+`; bare letters only in question cards | SPEC §6 |
| `esc` never clears the input; `ctrl+u` does | SPEC §6.2 |
| `ctrl+o` replaces `ctrl+r` for unfolding | SPEC §6.1 |
| Canonical names `/mode`, `/effort`, `/resume`, `/keys`, `/settings`; old names stay as aliases | SPEC §10 |
| `bypass` stays in the Shift+Tab cycle; it is not opt-in | earlier roadmap |
| Nothing is released: no tags, no releases, no publishing; the repo stays private | earlier roadmap |

**Stop and ask Camilo when:**
- a decision isn't covered by this file or `SPEC.md`;
- the spec asks for something ratatui or the terminal cannot draw;
- a gate can only be made green by lowering a bar (coverage, lints, `debt`,
  deleting or weakening a test, raising the guide budget);
- the reviewer and the implementer still disagree after two rounds;
- a change would alter behaviour an ACP editor or a one-shot script sees,
  beyond what a PR row says.

Stopping means: leave the branch and any PR as they are, write what happened
and what is needed on the PR (or a new issue), and end the run.

## How the roadmap runs

One workflow run per PR: an implementer in a fresh git worktree, then an
independent reviewer (at most two fix rounds), then the run opens the PR; the
main session merges it and starts the next run.

| Step | Who | What |
|---|---|---|
| 1 | Implementer (fresh agent, own worktree) | Reads this file, `GUIDELINES.md`, `design/tui/SPEC.md` (the sections its row names) and the mockups it touches. Records `just debt`. Builds the PR with its tests. |
| 2 | Implementer | Runs every gate and fixes failures until all pass. |
| 3 | Reviewer (separate fresh agent) | Reviews the diff against `GUIDELINES.md`, the SPEC sections and the row's *Accept* line: correctness, the key grammar, tokens only, tests that really check the behaviour, no bar lowered. Approves or lists findings. |
| 4 | Implementer | Fixes the findings, reruns the gates, back to step 3. At most two rounds, then stop and ask. |
| 5 | Run, then the main session | The run opens the PR with the gate results and the review history. The main session squash-merges it and starts the next run. |

Context rules: each agent starts fresh; state between PRs lives only in
`main`, this file and the PRs; the run keeps only summaries.

## Phases and PRs

Size: S under a day, M a few days, L about a week, each including tests.
All paths are under `clients/cli/src/` unless they say otherwise.

### Phase 1. Foundations

- [x] **PR 1. Theme tokens, theme and colour detection.** (M) SPEC §4.
  - A `theme` module with every token of `design/tui/tokens.json` (dark,
    light, 24-bit and 256-colour, the colour-blind diff set) and one
    `Theme` value the renderers read.
  - Move every colour into it: `theme.rs`, `USER_BAR_*` in `turn/render.rs`,
    `ADD_BG`/`DEL_BG`/`HUNK_COLOR` in `turn/diff_render.rs`, the syntax
    colours in `markdown/highlighter.rs`, the meter ramp in `tui/status.rs`,
    the `Color::Reset` uses in panels.
  - Config: `ui.theme = auto | dark | light` (default `auto`) and
    `ui.diff_palette = standard | colour-blind-safe`, with defaults in the
    config schema.
  - Detection: OSC 11 background query with a 100 ms timeout (skipped when
    stdout is not a terminal), `COLORTERM` for 24-bit, `NO_COLOR` for none.
  - No visible redesign yet: today's screens, drawn from tokens.
  *Accept:*
  - A test fails if `Color::Rgb(` or `Color::Indexed(` appears outside the
    theme module; the only allowed exception is `tui/screenshots/raster.rs`.
  - A test checks the module's values against `design/tui/tokens.json`.
    It is deleted with the folder in PR 17.
  - Tests cover each detection branch: light reply, dark reply, no reply,
    `NO_COLOR`, 256-colour.

  *As built:* `theme/` declares each token once (a `Token` enum and the
  `Theme` fields); renderers call `theme()`, a process-wide value installed
  by `terminal::setup` (tests swap it per thread with `with_theme`). Old
  constants map by role: `PRIMARY` accent, `DIM_COLOR` hint, `THIRD` muted,
  `ADD_COLOR` ok, `ERROR_COLOR` err. `SECONDARY` has no token, so its uses
  took their role's: list labels `text`, info rows `info`, inline code and
  `/command` `accent`, code keywords `syn_keyword`, folders `info`,
  footnote references `muted`. Tool warnings use `warn`; diff gutters
  `sign_*`, tints `diff_*`, hunk rows `hint`; the meter ramps `text` to
  `accent` (`Theme::ramp`, `accent` below 24-bit). System-notice prose
  keeps `Color::Reset` (a test pins it). OSC 11 is sent with a DA1
  request on stdin's terminal (`/dev/tty` only when stdin is not one),
  waited on with `rustix` poll (already in the tree): only a reply within
  100 ms counts, but reading goes on to the DA1 answer (at most 1 s) so a
  late reply never reaches the input as keys. A device poll cannot wait on
  (macOS answers `POLLNVAL` for the `/dev/tty` alias) is no reply at once,
  never a blocking read; tests run the exchange on a real pseudo-terminal. Edit fields take an explicit `editing` flag, never read
  off the value's colour (`NO_COLOR` makes every colour the same).
  `ui.*` is read at start-up only; an unknown value is a config error.

- [x] **PR 2. Glyphs, formats and wording.** (S) SPEC §5, §8.
  - One glyph vocabulary: an enum with one meaning per glyph. Remove the
    overloaded ones (`◉`, `◐`, `☑`, `⎿`, `┃`, `⚠`).
  - One formatter each for durations, token counts, paths and empty values.
    This replaces today's four time formatters.
  - One label style: sentence case, no trailing colons, no snake_case.
  *Accept:* tests pin each glyph's meaning and each formatter's output. A
  test fails if a status glyph is written as a literal outside the vocabulary.

  *As built:* `glyph.rs` holds `Glyph` (the 17 glyphs of §5, each with its
  symbol, marker, token and meaning; `SPINNER` for the frames) and
  `format.rs` the formatters: `duration` (rounds down; a whole second drops
  `.0`, so `14s` as in the mockups; `whole_seconds` keeps the live line in
  seconds from `0s`), `tokens`, `path` (relative to the current directory,
  shortened from the left to fit the tool row), `Unset` (`default`,
  `not set`, `••••••••  set`) and `label`. The glyph test scans
  `clients/cli/src` outside test code, comments, `glyph` and the
  screenshot rasteriser; `→` and `└` also name an arrow key and a table
  corner, so for them only a string opening with the marker counts.
  Replacements: `⎿` became `└`; the diff's `┃` rule went (summary `└`, fold
  rows indented); `⚠` became `▲` in `warn`; a cancelled turn is `⊘`, not
  `✗`; a running tool is `⠋`, not `●`; your message is `▌`, the focused row
  `›` (both were `❯`); the meter cells are `▰`, empty ones `line`. Toggles
  in the capabilities panel say `on`, `off`, `mixed` or `locked` (a slot's
  options stay `●`/`○`, padded to the words' column); skills show trust in
  words only; choose-one lists show `○` for the other options; the context
  panel's legend dot and the help tabs' `‹ ›` went; task lists print `[x]`/`[ ]`. Status line labels
  lost their colons (`model gpt · effort high`). The ACP crate keeps its
  `⚠` text prefix (what an editor sees is outside this row), and slash
  results keep `i`/`!` until PR 9 makes them notices; the status line's
  `⏵⏵` mode mark waits for PR 4's mode dot.

- [x] **PR 3. Keymap, esc ladder and hint rows.** (M) SPEC §6.
  - A keymap of semantic actions per context: input, sheet, question,
    detail, file picker.
  - The esc ladder. `esc` never clears the input; `ctrl+u` does.
  - `shift+tab` is input-only, `?` works only on an empty input, and
    `ctrl+o` is reserved for the detail view (PR 15).
  - Hint rows are generated from the keymap by one renderer. This replaces
    `render_hints`, the file picker's hand-built row, the approval prompt's
    string and the spinner's inline text.
  *Accept:*
  - Tests walk the esc ladder in order.
  - A test checks that every key a hint row shows is accepted in that
    context, and every accepted key is shown.
  - `esc` with text in the input keeps the text.

  *As built:* `keymap.rs` holds `Key`, the semantic `Action`s (each with
  its hint words), `Binding` and a `Keymap` per `Context`; `hint_line` is
  the one row renderer (§9.2 style; too narrow, it keeps the last hint, then
  the first). `events/keys.rs` resolves every key through the keymap of the
  context holding the keyboard, and `escape_step` is the ladder. `esc`
  closes the command list or file picker until the input text changes; with
  a sheet open under a question, `esc` goes to the sheet first (ladder
  order) while other keys still answer the question. Accepted without a
  hint, as the spec's own rows do: typing, and the app keys (`ctrl+q`,
  `ctrl+c`, `ctrl+l`, `ctrl+r` until PR 15), which the keys sheet (PR 7)
  will list. `ctrl+c` means §6.1's one thing in every context: from a
  sheet it stops the turn and the sheet stays (it no longer backs out like
  `esc`); from a question it stops the turn and the card closes with it.
  Until PR 5 draws the input's row, `/help`'s input section names `?`,
  `ctrl+u` (clear) and `esc` (never clears). Panels keep their own keys until PRs 6–8, but each declares a
  keymap per state and `ActivePanel` passes it nothing else, so their rows
  now show all they accept (`home`/`end`, `tab`, `esc/←`, the bare `s`,
  `d`, `r`, `a`, `h`; `/model` settings' `⌫ clear field` was never
  handled and went). The detail context is declared for PR 15. The input's
  row is built and tested but drawn with the input box in PR 5; the live
  line shows `esc stop` only while `esc` would stop. Gone: `→` running the
  highlighted command, the file picker's `n/N` counter (§9.14 has none),
  and `ctrl+c` arming quit with text typed (§6.1: an empty input). The
  question row is `y allow · n deny · enter allow · esc deny` until PR 13.

### Phase 2. Chrome

- [x] **PR 4. Status line and live line.** (S) SPEC §9.3, §7.
  - The status line: mode dot and word, model, effort, profile, and the
    meter. The meter turns `warn` at 80%.
  - Width tiers: at least 100, 60 to 99, under 60.
  - It is always rendered, with any sheet, palette, picker or question open.
  - The live line replaces the spinner line.
  *Accept:* render tests at 120, 80 and 50 columns; with a sheet open the
  status line is still drawn; the bypass mode shows `warn`.

  *As built:* the status line is the live area's last row on every frame;
  a panel, palette or picker stacks above it. Short of rows, the live
  block gives up rows, then the dropdown (`ChromeLayout::heights_within`);
  the input and the status line never do. `tui::WidthTier` holds §7's
  tiers. The model slot shows the id without its provider, as the mockups
  do; the minimal tier's short name is the id's first word (`nemotron`).
  The mode dot is `Glyph::Chosen` in the mode's colour. The meter fills in
  `accent` (`Theme::ramp` and its test went with their only user) and
  turns `warn`, figure included, at `BudgetLadder`'s `proactive` (80%; the
  guide forbids a free-standing fraction); the figure rounds down. The
  `(shift+tab to cycle)` hint left the status line (`/help` lists it; PR 5's
  input row will show it); an armed `ctrl+c` still borrows the left half.
  The live line uses §7's ` · ` (the mockups space it like hints), counts
  the output tokens (the meter shows what the model reads), and draws
  `Working` in `accent`, not bold, as the mockups do. The narrow mockup's
  5-cell meter lost to §9.3's 10 cells.

- [x] **PR 5. Input box.** (S) SPEC §9.1, §9.2.
  - A rounded border (`line`, or `hint` when focused), the placeholder, and
    continuation rows.
  - `/command` and `@path` are highlighted.
  - A disabled state while a question is open.
  - The hint row under the input.
  - Queued messages keep working.
  *Accept:* render tests for empty, typing, multi-line, disabled and queued.

  *As built:* the box spans the full width with one column of padding, so
  `❯` sits in §7's content column 2 and text ends two columns before the
  edge. `tui::input::InputLook` follows the keymap's context: focused
  (input or file picker; border `hint`), unfocused (a sheet; border `line`,
  text `hint`, no placeholder, as the sheet mockups show the input) and
  disabled (a question; border `line`, all `hint`, no caret; typed text
  stays visible in `hint`). The prompt is accent, not bold (§4 lists no
  bold for it). The focused placeholder leaves the caret's cell before it,
  as the mockups do. An `@path` is an `@` starting a word with a path after
  it (`a@b.c` stays plain); a `/command` is highlighted only when known
  (the palette mockup's partial `/mo` loses to §9.1). The hint row
  (`Section::Hints`, in the content column) is the input keymap's row,
  drawn only while the input has the keyboard: a sheet and the file picker
  carry their own, and a question's keys stay in its block above, so the
  approval mockup's sentence under the input is not drawn. The command
  list has no keys row until PR 10, so the input's row (its `↑↓ move ·
  enter run …` state) stays under the box while it is open. Short of
  rows, the hint row gives up its row after the dropdowns, before the
  input box or the status line (a layout test and a render test check it).

### Phase 3. The sheet

- [x] **PR 6. The `Sheet` widget, and the choose-one panels on it.** (L) SPEC §9.12.
  - One `Sheet` provides:
    - the title row with its scope;
    - tabs, the filter and groups;
    - the six row kinds;
    - the detail line and the generated hint row;
    - scrolling with the focused row kept visible;
    - an inline field editor;
    - a confirmation question.
  - Migrate onto it: permissions, effort (thinking), profile, logger.
    `ctrl+s` saves as default.
  - Delete the four `●` list renderers.
  *Accept:*
  - Render tests for every row kind and for the editing state.
  - A test drives the filter: letters filter, and a bare letter is never an
    action.
  - The four panels behave per SPEC §6, and their old files are gone.

  *As built:* `panels/sheet.rs` (drawn by `sheet/render.rs`) holds only
  what the user is doing: focus (by row id, so it survives filtering and
  new rows), the filter, the one field editor and the question. A panel
  builds the rows and answers `SheetEvent`s (`SheetOwner`; a blanket
  `PanelChrome` impl does the rest). The four live in `panels/settings.rs`,
  titled by their future tab (Permissions, Effort, Profile, Logs).
  Every sheet has a filter (§3: same filter everywhere): label,
  description or group, any case; space is never filter text (it
  toggles). Keys: `enter` chooses, `space` toggles toggle rows only,
  `ctrl+s` replaces `s`; `home`/`end` and `←` closing went (§6.1).
  `ctrl+s` sits on the title row as in the model mockup (`esc close`
  otherwise, as in settings); the hint row shows the rest, and `ctrl+s`
  too when the title row has no room. Rows follow §9.12's diagram, not
  the mockups' half-row gaps: title, one blank row, tabs, filter, list,
  detail, hints. Group headings sit in the content column, rows behind a
  ` › ` lead and a mark column; the focused label is bold (§4). The field
  follows its label, underlined (§9.12 over §4's "active tab only"); its
  caret, like the filter's, is the terminal cursor, as in the input box.
  A destructive action asks on the detail line (`⊘ … ?`, `enter delete ·
  esc keep`). The list asks for at most 12 rows and scrolls; short of
  rows the sheet drops its gap, detail, tabs, filter and title before the
  list, never the hint row (60% and short terminals: PR 16). Value, link,
  action and locked rows, tabs and `without_filter` wait for PRs 7–9
  (`allow(dead_code)` outside tests). Logs opens on its `Logging` switch,
  levels under a `Level` group, saved at once; the scope words are fixed
  (`~/.lulu/config.yaml` is always `StorageDirs::lulu_home`).

- [x] **PR 7. List panels on the sheet.** (M) SPEC §9.12, §10.
  - Sessions, with a `ctrl+d` delete behind a confirmation.
  - Skills.
  - Capabilities, with capability settings as a link sub-screen.
  - Context and Status, read-only.
  - Help, which becomes the keys sheet. It is grouped by context and reads
    command metadata from the catalog; `help.rs`'s hand-kept lists go.
  *Accept:*
  - Deleting a session asks first.
  - The keys sheet lists every key of the keymap and every catalog command.
  - Render tests for each panel.

  *As built:* the `Sheet` gained `read_only` (value rows are facts, `enter`
  edits none), `deleting` (`ctrl+d` on any row but a destructive action,
  asked on the detail line, answered by `SheetEvent::Delete`), `loading`
  (`enter load` on actions), `going_back` (a sub-screen: `esc back`,
  `SheetEvent::Back`), secret value rows (masked field, redacted from
  `Debug`; a paste on the row is dropped, never put in the filter), a
  row's own question (`asking`: `⊘ Delete session 3fa2c1?` then
  the title in `muted`, as the states mockup), and two scopes: `saved in
  ~/.lulu/sessions` and `read-only` (§8 has no word for a sheet that
  changes nothing). The label column stops at 32 cells; a longer label
  overflows it instead of being cut. Sessions: one action row each (title,
  turns · saved at; id · model · folder on the detail line). Skills: a
  project skill is a toggle (`on` = trust pinned in the config), a global
  one locked (always trusted), under Project and Global; the bare `r` went
  for a Reload action row (letters filter). Capabilities: toggles and
  locked rows, and a slot (web search) is one link showing its backend in
  use, whose sub-screen holds the slot's switch, the backends as choices
  and each backend's settings; labels are sentence case (`Web search`,
  `DuckDuckGo`). The mockup's Core / Search groups are not drawn: the
  registry has no categories. `CapabilitySettingsPanel` and its edit buffer
  went here (one of PR 8's five); `/ddg`, `/exa`, `/tavily` open that
  sub-screen on the backend's first setting. Context and Status are
  read-only fact sheets (Status's sections are groups, its warnings a last
  group it opens on); Context's usage colours went with the hand-drawn
  rows, and `CommandResultPanel` went (its tone stays for slash results
  until PR 9). The keys sheet (`panels/keys.rs`) lists Input (every input
  state), File picker, Sheets (`sheet::KEYS`, which every sheet keymap is
  built from, plus `letters filter the list`), Questions, each with the app
  keys only it answers to (`ctrl+l`, `ctrl+r` under Input and File
  picker), and Everywhere (the app keys every context shares: `ctrl+q`,
  `ctrl+c`), then Commands and Skills from `slash::palette`; it opens
  on the input's keys and `enter` runs a command. The detail view's keys
  join with PR 15, the four form panels' own keys with PR 8.

- [x] **PR 8. Form panels on the sheet.** (L) SPEC §9.12.
  - Model, with provider tabs, a provider edit sub-screen (`ctrl+e`) and
    the model settings form.
  - MCP: the server list, the editor, and a delete confirmation.
  - Browser, telemetry, and ddg / exa / tavily.
  - Delete `panels/chrome/`, the five edit-buffer state machines and the
    extra scroll implementations.
  - This also fixes the MCP editor's cursor, which ignores the scroll offset.
  *Accept:*
  - No panel keeps its own edit buffer or scroller.
  - The cursor lands on the edited field at every scroll offset (a test).
  - Every form scrolls on a 24-row terminal.

  *As built:* `ActivePanel` holds `SheetOwner`s only: `PanelChrome`,
  `panels/chrome/`, the five edit buffers, `render_table_list`,
  `navigation.rs` and `Keymap::field` went (the field's row gains `ctrl+u`);
  `scroll_offset` is the one scroller (the palette's until PR 10). A test
  fails if panel code outside the sheet reads a key, types, scrolls or sets
  the cursor. Owners gained `refresh`, called by the viewport sizing,
  `tui::render` and the key path before its keymap, so rows follow a model
  list, an MCP server or Chrome (a test per call site). The
  cursor is drawn with its row, so it follows the scroll; a test edits every
  field of every form on a crowded 24-row terminal. Model: provider tabs
  (`←→ provider`), models as a choose-one list (`enter use`), `ctrl+e` the
  provider (key masked and typed fresh, base URL, `Strict tool calls` for
  OpenAI), and a `Model settings` link to the model in use's settings
  (`space` use and `enter` settings on any model went). Its scope is
  `saved to …`, not the mockup's session scope and `ctrl+s`: choosing a
  model saves it (per-session models are out of this roadmap); the
  mockup's `ctx` column and third endpoint tab have no data. A failed list
  says why in `err`. MCP: servers are links, then add, reload and
  disconnect as actions (bare `a` `h` `r` `d` went); a server's form keeps
  today's fields, not the mockup's per-variable rows and `Enabled`; a
  secret in Env or Headers shows the §8 mask (`GITHUB_TOKEN=••••••••`),
  and saving the mask back keeps it. A failing server's value is in `err`.
  Browser's run state is its detail line. Value rows gained a `unit`
  (`45 seconds`), and a long value loses its end to the label.

- [x] **PR 9. `/settings` and the command names.** (M) SPEC §10.
  - `/settings` with the tabs Model · Permissions · Effort · Profile ·
    Capabilities · Integrations · Logs.
  - Every old command opens its tab, with its row focused.
  - Canonical names and aliases: `/mode` (`/permissions`), `/effort`
    (`/thinking`), `/resume` (`/session`, `/sessions`), `/keys` (`/help`),
    `/settings`.
  - Slash results become notices (`→`), not tool rows (`slash/feedback.rs`).
  *Accept:* tests for every alias; `/permissions bypass --save` still works;
  no slash result renders as a tool row.

  *As built:* `panels/settings/tabs.rs`: a `SettingsSheet` holds one page,
  the owner the tab's command opened before (built on each tab switch from
  a `SettingsContext`, which `App::refresh_panel` renews before every key
  and frame: a model swap keeps the sheet open, so the Effort tab follows
  it, and `set_thinking` refuses a level its provider lacks); `ActivePanel` lost its nine settings variants for
  `Settings`. A page's list is titled `Settings` with the tab row; a
  sub-screen keeps the tab row (form mockup) and its title behind the trail
  `Settings  ›  <tab>  ›` (short of room the trail goes). `←→` switch tabs
  from any level but a field. `/settings` opens the tab last shown
  (`App::settings_tab`, Model at first). Choosing a mode, effort or profile
  still closes the sheet (PR 6). Model: the providers are groups, not tabs
  (spec over mockup: §9.12 has one tab row and §6.1 gives `←→` to it), one
  choose-one list across them; `←→ provider` went. A provider listing no
  model shows a `Provider` link saying why (loading, none, its error in
  `err`), which opens its details like `ctrl+e`. Integrations links `MCP
  servers`, `Browser` and the registry's search backends (under `Web
  search`); each opens its sheet as a sub-screen, `esc` back one level; a
  backend opens PR 7's web-search sub-screen on its first setting. Mid-turn
  the MCP sub-screen is read-only, and while a reply is pending (a
  reload, a model change) the sheet is too, but `esc` still goes back and
  `←→` still switch tab. Telemetry joined Logs as a group (`TelemetrySheet` went; `Enabled` is
  `Export spans`). Without a model the Effort tab says so. `/resume <id>`
  loads; `list`, `load`, `delete` still work; `?` runs `/keys`. ACP keeps
  its own `/permissions`, `/thinking`, `/session` (what an editor sees).
  Results are `→` notices (`TurnBlock::System`) or `✗` errors; warnings
  became notices (§5 has no warning notice), and `command_output`,
  `CommandResultTone` and the tool rows' `i`/`!` went. An automatic
  compaction (`Compacted`) is the `/compact` notice (TUI only; ACP and
  one-shot skip the event). Wording follows
  §9.9 (`Permission mode is bypass for this session`, `Saved as default:
  effort high for openai`); a notice keeps System's prose colour until PR
  11. The `!cmd` row stays a tool row: it is the user's command.

- [x] **PR 10. Palette, file picker and welcome.** (M) SPEC §9.13, §9.14, §9.16.
  - `ctrl+k` opens the palette with groups: Commands, Settings (every
    settings row, with its value), Skills and Recent sessions.
  - `/` at the start of the input opens it filtered to commands.
  - The `@` file picker becomes a sheet.
  - The welcome block replaces the block-art banner (`runtime/banner.rs`).
  *Accept:* render tests for the palette, the file picker and the welcome at
  120 and 50 columns; the palette finds a settings row by its value.

  *As built:* `panels/palette.rs` builds the rows; `matching` keeps the
  groups' order and ranks within each (`palette/fuzzy.rs`: starts with,
  holds, letters apart, then a command's alias or a setting's value; a
  command or skill is matched by its name after the slash, so `/e` leads
  with `/effort`, not `/browser`), the typed characters bold
  (`Row::hits`). `ctrl+k` (an app key of the input and
  the file picker, shown as `ctrl+k everything` on the empty input's row as
  in the welcome mockup) opens `PaletteSheet`: an untitled sheet
  (`Sheet::untitled`) whose owner filters (`filtered_by_owner`), with the
  five newest sessions. A setting is a `Tab › Row` link with its value
  (`Row::value_words`; the chosen option says `in use`); `enter` opens its
  tab on it. The Model tab's model list is fetched live, so the palette
  lists every provider's details and the model in use's settings instead
  (the mockup's `Model › Base URL`), which open their sub-screen
  (`ModelSheet::focus`). A command runs, `tab` completes it into the input
  only while the input is empty, a session loads. A name typed whole (or an
  alias) takes the focus whatever its group (`matching_focused`), and a
  command label wider than the label column is cut with `…`. `/` keeps the
  input's keyboard and keymap; `palette_idx` counts moves from that first
  focus, and `tui/palette.rs` draws `cmd_focus` (the same match) as that
  sheet, Commands then Skills only (the row's "filtered to commands": no
  Settings under `/mo` as the mockup has); its hint row is the input's
  (with `shift+tab mode · ctrl+u clear`, PR 3) and the input's own row goes
  (§7). Space never types into a filter. The file picker is a `Files` sheet
  scoped `in ~/…` (`Scope::Folder`), a path's folder in `muted`, the typed
  part bold, `folder` on the right; its title row carries `esc close` like
  every sheet's. The welcome block (`runtime/welcome.rs`) is gathered once
  and kept on the App for reflows: version, workspace, branch (read from
  `.git`, worktrees too), three languages (new
  `CodeIntelligence::languages`, walked on a detached thread in TUI mode
  only, so quitting never waits for it, and waited on at most 500 ms),
  Model, Mode and its blurb, Effort, Guide (`guide_files` of
  workspace-context), three recent sessions (`format::ago`); facts use §8's
  ` · `, not the mockup's `  ·  `.

### Phase 4. Transcript

- [x] **PR 11. Messages, steps, notices and problem states.** (M) SPEC §9.4–§9.6, §9.9, §9.10.
  - Your message is shown in full with `▌` (6+ lines fold).
  - Step rows: verbs, meta, three or more reads fold into one row, and the
    `└` rules.
  - Notices.
  - The four problem-state shapes, each with its keys.
  - The turn footer.
  *Accept:* render tests matching `working`, `done` and `states`; a
  multi-line prompt is no longer cut to one row.

  *As built:* your message sits in the content column on the terminal's
  background (no `raised` bar), wrapped; over 6 wrapped rows it shows 5 and
  `… N more lines` in `hint`. `turn/step.rs` names a step: `read` Read;
  `text_search`, `ast_search`, `web_search` Search; `edit` Edit; `write`
  Create; `bash` and `!cmd` Run; `web_fetch` Fetch; `browser_*` Browse; an
  MCP call its tool's name, and any other tool (`repo_map`) its own (no
  tool asks, so `Ask` is unused). Meta is the result's size (`112 lines`,
  `4 matches`, `200+ matches`, a failed run's `exit 101`) and time; a
  running step says `running 4s`. No `12 passed`: the `io` capability
  reports no test count. Short of room the meta goes, never the row's
  margin. Reads (or searches) fold by verb, as the mockup's Read, Search, 3
  reads: `scrollback/fold.rs` holds settled ones in `held_steps`, drawn in
  the live area while the run may add to them; 3 or more print as one
  `TurnBlock::Steps` row (count, `▸`, summed time), fewer one row each.
  `└` rows only for failures (a run's last 3 lines, else the error); the
  running run's last line is not drawn, as no event streams a tool's
  output; `!cmd` keeps its whole output (the user's command). Edit and
  Create rows with a diff wait for PR 12. Notices are all `muted`; the
  compaction notice is `Compacted 42 messages → 6` (the event counts
  messages). Problems (`turn/render/problem.rs`): `Incomplete` holds the
  `TurnIncomplete` (title, `detail()` as the cause, keys; the second strike
  is `Stopped again…` without `enter resume`), a turn's `AgentEvent::Error`
  is `Failed` (`The turn failed`, or `Lulu could not run the turn` from the
  session layer: the event is only a message, so no `Model server
  unreachable`), `Cancelled` carries its time, the draft row says `Draft
  rejected by grounding: …`, not italic, and a command's `Error` takes the
  same shape without keys. The `enter` keys are real: `InputState::redo`
  binds `enter` on the empty, idle input to `resume` (sends `continue`:
  any message resumes) or `try again` (`/retry`; a failed run only, not a
  session-layer failure, which would repeat), first on the input's
  row, until a turn starts or the session changes. Spacing: the draft row
  joins the steps (states mockup), and every problem is a block of its
  own. The footer was already §8's (`2k`, not the mockup's `2.0k`: PR 2).

- [x] **PR 12. Diffs.** (M) SPEC §9.7.
  - Diff rows use the tokens; syntax colours stay.
  - A sign cell, a hunk header, folding after 12 rows, and a new file shows
    its first 3 rows.
  - Word-level emphasis inside changed line pairs (new: a word diff).
  - `ui.diff_palette` is honoured.
  *Accept:* render tests matching `diffs` in dark, light and colour-blind;
  in 256-colour dark mode rows are not tinted and words are.

  *As built:* `turn/diff_render.rs` returns a `Diff` (verb, path, counts,
  rows) and `render/tool.rs` draws its step row, `✓ Edit    path    +2 −1 ·
  22ms` (a new file `Create … +24`; a write over an existing file is an
  `Edit`), replacing `✓ Update(path)` and its `└ Added …` row. A row is the
  gutter, 2 cells, the number, a 4-cell sign cell (`−` is U+2212), then the
  code (`text` for a language the highlighter lacks); the tint runs from the
  cell after the gutter to the right margin, and an unpainted token (256-colour
  dark, `NO_COLOR`) paints nothing. One row of context each side, as the
  mockup (was 3). Every hunk not starting at line 1 has a header, which
  replaces the `… (N unchanged lines)` gap rows; its name is a language-blind
  guess (`diff_render/scope.rs`: the nearest `fn`, `def`, `class`, `impl` …
  line indented less than the hunk), else `⋯ lines 38–43` alone. The fold
  counts hunk headers among its 12 rows and code rows in `N more lines`,
  and never ends on a header (it drops one whose rows it would cut).
  The fold row has no `ctrl+o` until PR 15 binds the key (nothing binds it
  yet). Words (`diff_render/words.rs`): the n-th removed row of a run pairs
  with the n-th added one; words are identifier runs, space runs and single
  punctuation; a pair sharing no word is a replaced line, not emphasized. A
  diff is a block of its own (`BlockKind::Diff`), as the mockup spaces the
  edit from the new file. `ui.diff_palette` was already read at start-up
  (PR 1); the counts stay `ok`/`err` in the colour-blind palette, as §9.7 says.

- [x] **PR 13. The question card, and session allow-rules.** (M) SPEC §9.11.
  - The inline approval card: `Allow once`, `Allow <program> for this
    session`, `Deny, and tell Lulu why`.
  - Confirmations for every destructive action.
  - New: the permission capability keeps per-session allow-rules in
    `SessionState`, keyed by tool and program. They are never saved.
  - ACP offers the same session option through its permission options.
  *Accept:*
  - Allowing `cargo test` for the session lets the next `cargo test` run
    without asking, while `cargo build` still asks.
  - Tests in the TUI, ACP and the permission capability.
  - One-shot still denies every approval.

  *As built:* `capabilities_core::SessionRule` is what an allow for the
  session covers: any tool but `bash` whole (`edit`, an MCP tool), and a
  `bash` command only in a positive shape (Camilo, 2026-09-29, after a
  blocklist of dangerous shapes failed five review rounds): words split on
  space and tab; the program a bare name (no path, quote, glob, `~`, `=` or
  `.`) that is neither a runner (shells, `env`, `sudo`, `xargs`, `find`,
  `source`, `nohup`, `timeout`, `ssh`, `npx`, `arch`, `gxargs`, `noglob`, `taskpolicy` …) nor an interpreter or
  evaluator (`python3`, `node`, `perl`, `sed`, `awk`, `jq` …; matched
  lowercased, version digits dropped); then, as the first word only, a
  bare subcommand (`[a-z][a-z0-9-]*`) that is not a runner's (`run`,
  `exec`, `x`, `dlx`, `shell`, `develop`, `debug`, `compose` …) and is not
  itself a runner or interpreter, so an unlisted runner still gets no rule
  for one (`valgrind node`, `which python3`); then plain
  flags only (`--[A-Za-z0-9][A-Za-z0-9-]*`, or `-` and one or two
  characters: no value, so an attached one such as `-Osh` or `-fevil` means
  no rule; a one-character value, `-Ox`, still passes). The rule is
  `program subcommand` (`cargo test`, covering `cargo test --lib`, not
  `cargo build`) or `program` (`ls -la`: `ls`). Any other word (a script, a
  path, a pattern, a flag's value, shell syntax) means no rule, so no
  session choice, only Allow once: `cargo test foo`, `git --no-pager diff`,
  `python3 run.py`, `uv run pytest`. The approval mockup's `cargo test -p
  lulu status` has a free argument, so the render test shows `cargo test
  --workspace`. Skills' trust prompt (`use_skill`) is covered by its skill
  (`Allow review for this session`). The session layer names
  the rule on `ApprovalRequest` (`session_rule`); `ApprovalResponse` carries
  an `ApprovalAnswer` (`AllowOnce`, `AllowForSession`, `Deny`) instead of
  `allow`, and `ApprovalDecision` gained `AllowForSession` (skills' session
  grant of that skill; `Allow` trusts the one call). Permission checks the
  rules after a caller's decision and read-only, before the ask and auto mode's classifier. ACP
  adds an `allow_always` option `Allow <rule> for this session`; its other
  options keep their labels. The card (`tui/question.rs`, from
  `app/question.rs`): `warn` border in the content column, a title by verb
  (`Run a command?`, `Edit a file?`, `Create a file?`, `Use <tool>?`) with
  the mode's reason on the right, the preview (`$ command`, `in <dir>`; an
  edit or write as §9.7's diff, read from the file once and folded after 6
  rows so the card fits 80×24; else one summary line), the choices (focused
  bold on `raised`, letter on the right), no half-row gaps. `↑↓ move · enter
  choose · esc deny` sits under the card; the letters are `Keymap::choices`,
  shown on their rows. `Deny, and tell Lulu why` (`n`, and `esc`, its safe
  choice) denies the call and stops the turn, exactly as `esc` does, so the
  input is yours: you type the reason as your next message, and the normal
  unfinished-turn resume takes over (its journal note, the question, a
  required tool call); a test runs it through the op loop with memory. A
  deny is never remembered: it covers that one call, and the same call
  asks again. Only `Allow <program> for this session` is kept (per
  session, never saved). ACP's `Reject` and one-shot's deny-all are as
  before. The mockup's `shift+tab switch to auto mode` is not bound (§6.1:
  input only). Sheets' destructive actions already asked on the detail line
  (PRs 6–8); `/resume delete <id>`, the one that did not ask, now opens the
  states mockup's card (`⊘ Delete session 3fa2c1?`, its title in `muted`,
  `enter delete · esc keep` inside). ACP's `/session delete` is unchanged.

- [x] **PR 14. Streaming assistant text.** (M) SPEC §9.8.
  - Assistant text streams into the live area as it arrives, and is
    committed to scrollback when its block closes.
  - Rejected drafts keep today's handling.
  *Accept:* a test that text appears before the block closes; `just dogfood`
  passes; nothing is printed twice to scrollback.

  *As built:* a closed markdown block was already printed at its blank
  line (`scrollback::collect_streaming_lines`); the block still being
  written, which drew nothing, now draws in the live area
  (`active_block_to_lines`) with the same markdown render it is printed
  with, over the live line, one blank row from each neighbour. The live
  area holds only what is not yet printed, so no row is in both; a test
  streams an answer (paragraphs, an open fence, a table) a character at a
  time and checks what is printed is always a prefix of the whole answer
  printed at once. A rejected draft is unchanged: its live text leaves for
  the `↻` row, never printed. Inline code gained `accent_soft` (§9.8). The
  run loop now takes a flush's rows, sizes the viewport, then prints
  (`events::flush_and_draw`, was size, print, size again), so a block that
  closes gives its live rows back first and is printed where it was drawn,
  with no gap under the status line. The old test pinning an invisible
  text tail now pins a blank one. *Decision:* while text streams the
  viewport stops two rows short of the screen (`ROOM_ABOVE_LIVE_TEXT`), as
  a scroll region needs two rows to print a closing block above it; a
  taller block shows its last rows until it closes. ACP and one-shot are
  unchanged (ACP already streams chunks; one-shot keeps drafts off stdout).

- [x] **PR 15. The detail view.** (M) SPEC §9.15.
  - `ctrl+o` opens the alternate screen for the last step, or the focused
    one.
  - Inside it, `←→` moves between steps, `/` searches and `y` copies;
    `esc` returns.
  - Reasoning and full diffs open here. Remove `ctrl+r` expansion from
    scrollback.
  *Accept:* tests for opening, navigating and returning; the inline
  viewport is intact after `esc`.

  *As built:* `ctrl+o` (`keymap::DETAIL`, an app key of the input and the
  file picker, where `ctrl+r` was) opens `app/detail.rs`'s `DetailView` on
  the last step, and `flush_and_draw` draws `tui/detail.rs` on the
  alternate screen (`Terminal::show_alternate_screen`; `leave_alternate_screen`
  puts the inline area back and clears its rows for a whole repaint, and
  runs before a screen clear, a scrollback rebuild, teardown, a signal or a
  panic). Steps (`turn/detail.rs`): tool calls, settled thoughts, rejected
  drafts, a folded run as its reads, read each frame from the printed,
  held and waiting blocks, so one that settles meanwhile joins the count;
  nothing prints and no reflow runs until the view closes. Content: an
  edit's whole diff (`diff_render::whole`: no fold, 3 rows of context), a
  run's whole command then its error and output, a read's excerpt, other
  tools' summary and data, a thought or a draft (under its reason) as
  markdown, their row with `▾`. `/` opens a field on the lower rule (`/
  query`, `2 of 5`; `enter next match · ctrl+u clear the field · esc close
  the search`; matches on `accent_soft`, the current bold); `y` copies the
  content as plain text, scrubbed, and says so there. A step's fold row now
  ends `ctrl+o` (not the question card's). `ctrl+r`, `expanded` and the
  toggle went with their tests; the keys sheet has a Detail view group.
  *Decision:* nothing printed takes a focus (§2), so `ctrl+o` always opens
  the last step, and a sheet or a question does not bind it; an approval
  closes the view so its card is seen. The meta stays right-aligned, before
  `step 3 of 7`; the whole diff keeps §9.7's hunk header (the mockup has
  none and starts one row higher).

### Phase 5. Fit and finish

- [x] **PR 16. Narrow and short terminals.** (S) SPEC §7.
  - Width tiers everywhere.
  - Sheets use the whole live area on short terminals.
  - Forms scroll.
  - Hint rows keep their first and last keys.
  *Accept:* render tests at 80×24, 60×20 and 50×16 for the main screen, a
  sheet and a form; nothing clipped, the cursor always visible.

  *As built:* the run loop's sizing records the screen's rows
  (`App::screen_rows`), and `Sheet::height_on` caps a sheet, the palette and
  the file picker at 60% of them. *Decision:* "short" is per sheet: 60% too
  few for its parts and five list rows (`SHORT_LIST_ROWS`); there it asks
  for all its rows, so a sheet that fits its share is never stretched (the
  settings sheet: 14 rows at 80×24, the whole live area at 60×20 and
  50×16). Short of rows (`ChromeLayout::shrink_order`), after the live
  block: a list capped at its share down to what it needs
  (`Sheet::least_height`: borders, filter, a row, keys, its question while
  asking; on a short screen it gives up none here, `least_height_on`), the
  hint row, blank rows, queued messages, the live line, the input down to
  one row (it scrolls to its caret), then the list, so on a short screen a
  sheet takes the whole live area however busy the turn; a question card
  keeps its title and choices (its blanks, keys row, then preview go first). *Decision:*
  PR 4's "the input never gives up rows" now means its box and one row.
  In a sheet the filter (the cursor's row) goes last, the detail line
  while it asks. A tab row too narrow keeps the active tab and its
  neighbours, `…` where others are left out. Below 100 columns a step's
  path is its folder and name (`format::short_path`, `…/slash/status.rs`);
  metas stay §9.6's (the narrow mockup's `12ms`, `4 · 8ms`, `4s` lose to
  it), and a message is not folded at 2 rows (§9.4). The question card's
  `in <dir>` shortens from the left (§8). Hint rows already kept first and
  last (PR 3). *Decision:* the field editor's first and last need 47
  cells, a 50-column sheet has 46: it keeps `esc cancel the edit` and
  `ctrl+u clear the field`. `render_tests/narrow_tests.rs` draws each
  size as the run loop sizes it (`viewport_height`); `just screenshots`
  records its rows too.

- [x] **PR 17. Golden screens, visuals and handover.** (M)
  - A render test for every mockup screen, in dark and light, at the
    mockup's size.
  - `just screenshots` regenerates the README visuals.
  - Move the rules that became true into `GUIDELINES.md` (within its budget)
    and `docs/`.
  - Delete `design/tui/` and PR 1's token test.
  *Accept:* goal checks 1 to 7 hold; the README shows the new design.

  *As built:* `render_tests/screens_tests.rs` draws the 13 screens (the
  mockups but `system`, the reference page) whole, as the terminal shows
  them: the printed rows with the live area under them
  (`render_tests::compose`, which `just screenshots` now uses too), or the
  alternate screen for `detail`; 120 × 32, `narrow` 80 × 24. Each is
  compared with a golden text file (`render_tests/screens/<name>.txt`,
  rewritten by the ignored `bless_the_golden_screens`) in dark and light,
  24-bit and 256-colour, and `NO_COLOR`; its colours must be tokens, every
  cell must play the same role (token and modifiers) in dark and light,
  and a few cells per screen carry the mockup's class. The fixtures reuse
  the existing tests' (`states_blocks`, `diffs_blocks`, `detail_app`,
  `picker_app`, `asking`). The rules moved to `docs/design/tui.md`, which
  keeps the spec's section numbers (the code cites "design spec §N") and
  says what was built; `GUIDELINES.md` points at it and the goldens, paid
  for by tightening five lines (18,084 bytes, was 18,095). PR 1's
  `tokens.json` test went with the folder; `the_accent_is_lulu_orange`
  pins the one value the doc names. The README visuals were regenerated;
  the rasteriser now paints the terminal's own colours from the theme
  (`bg`, `text`, the caret `accent`) instead of its own, and the tour's
  model sheet focuses the model after the one in use. *Decision:* the
  live area floats under the printed rows, as a terminal does (and the
  tour did), rather than sitting at the bottom as in the mockups, so a
  short screen ends in blank rows. *Decision:* the narrow screen's edit is
  one line so its 24 rows keep the message on screen; the full-size ones
  keep the mockups' content where the code draws it (differences are the
  earlier PRs' notes: whole messages, no running `└` row, providers as
  groups, the approval card's keys under it).

## Not in this roadmap

- A fullscreen mode, side panels or mouse support.
- Changing the model per session (the model is part of the bundle).
- Any release: no tags, no crates.io, no public packages.
