# Lulu TUI: "calm terminal" design spec

Status: approved direction, 2026-09-28. This is a proposal, not a description
of the code: `GUIDELINES.md` stays the authority on how the code works today,
and `ROADMAP.md` is the order in which this spec gets built. When the roadmap
is done, the parts of this spec that became true move into `GUIDELINES.md`
and `docs/`, and this folder is deleted (last roadmap PR).

Files in this folder:

| File | What it is |
|---|---|
| `SPEC.md` | This spec: the rules every screen follows |
| `tokens.json` | Every colour, dark and light, 24-bit and 256-colour |
| `mockups/index.html` | Static mockups of every screen, dark and light. Open in a browser. |
| `mockups/term.css` | The mockups' styles; each class maps to something ratatui draws |

The same mockups live on a private design canvas
(https://claude.ai/artifact/BLejsacE4QNzJe33Bjk7Z4). The files here are the
copy an implementing agent works from; they win if the two disagree.

## 1. Goals

1. Stand next to Zed, Claude Code and Codex without looking dated.
2. Make the experience as easy as possible: the next action is always on screen.
3. Make it consistent: every screen follows the same few rules.

## 2. Model: inline, not fullscreen

Lulu stays an **inline** terminal app, as it is today:

- Finished content (your messages, finished steps, diffs, answers, notices)
  is printed into the terminal's own scrollback with `insert_before`. It is
  never redrawn, except by the existing reflow on resize.
- The **live area** at the bottom is the inline viewport, redrawn every
  frame: the running step, the live line, the input, one open sheet or
  palette or file picker, the hint row and the status line.
- **One temporary full-screen view**: `ctrl+o` opens the detail view
  (alternate screen) for a step, a diff or the reasoning; `esc` returns.

Why: native scrolling, selection, copy and search keep working, the
conversation stays on screen after exit, and tmux and SSH behave. Claude Code,
Codex and Gemini CLI made the same choice. What this gives up (folding a
printed step in place, side panels) the detail view covers.

## 3. Principles

1. **One column.** The conversation is the product. Chrome stays at the edges:
   one input and one status line.
2. **Detail on demand.** Each step is one line. Output, long diffs and
   reasoning open with `ctrl+o`, never by default.
3. **One sheet.** Every setting, picker and list opens in the same component,
   with the same title row, filter, rows and keys.
4. **One key grammar.** Arrows move, enter chooses, space toggles, left and
   right switch section, esc goes back one level. Everywhere.
5. **One glyph, one meaning.** A symbol never means two things, and colour
   always comes with a glyph or a word.
6. **State stays visible.** Mode, model, effort and context never leave the
   status line. Every change says where it goes: this session, or saved.

## 4. Tokens

All colours come from `tokens.json`; nothing else may construct a
`Color::Rgb` or `Color::Indexed` (a test enforces this, see the roadmap).

| Token | Role |
|---|---|
| `bg` | Never painted: the main area uses the terminal's background (`Color::Reset`). Values exist for contrast checks. |
| `surface` | Background of a sheet, the palette, the file picker |
| `raised` | Background of the focused row in any list |
| `line` | Borders (input box, sheets, cards), the empty part of the context meter |
| `text` | Normal text |
| `muted` | Secondary text: paths, descriptions, notices |
| `hint` | Tertiary text: meta on the right, key hints' actions, placeholders |
| `accent` | Lulu orange: prompt `❯`, your message bar `▌`, focus `›`, running `⠋`, the active tab, the meter |
| `accent_soft` | Background of inline code spans |
| `ok` / `warn` / `err` / `info` | Status: done, needs attention, failed, informational |
| `diff_*`, `sign_*` | Derived from `ok` and `err`, see §9.7 |
| `syn_*` | Syntax colours for code and diffs, derived from the palette |

**Theme selection.** A new setting `ui.theme: auto | dark | light`, default
`auto`. `auto` asks the terminal for its background with OSC 11 and a 100 ms
timeout, and picks light when the reply's luminance is above 0.5; no reply
means dark.

**Colour depth.** `COLORTERM` of `truecolor` or `24bit` uses the `rgb`
values; anything else uses the `ansi256` values; `NO_COLOR` set emits no
colour at all. In 256-colour dark mode diff rows are not tinted (`null`):
only the changed words get a background.

**Diff palette.** `ui.diff_palette: standard | colour-blind-safe` swaps the
diff pair for blue (added) and orange (removed).

**Modifiers.** Bold: verbs, titles, the focused choice. Italic: comments,
`locked`. Underline: the active tab only. Never `DIM` (use `hint`), never
blink, never reverse video.

## 5. Glyphs

One meaning each. Nothing else may be used as a status marker.

| Glyph | Colour | Meaning |
|---|---|---|
| `❯` | accent | The input prompt |
| `▌` | accent | Your message (every line of it) |
| `◇` | hint | The model's reasoning, folded (`▸`) |
| `✓` | ok | Step done |
| `⠋` (braille spinner) | accent | Step or turn running |
| `✗` | err | Failed, always followed by a cause and a next step |
| `⊘` | warn / hint | A question waiting on you (warn), or stopped by you (hint) |
| `▲` | warn | Turn stopped before finishing |
| `↻` | hint | Draft rejected and retried |
| `→` | muted | A notice from Lulu (a setting changed, compaction, saved) |
| `›` | accent | The focused row in any list |
| `●` / `○` | accent / hint | Choose-one lists: the chosen option / the others |
| `▸` / `▾` | hint | Folded / unfolded |
| `└` | hint | A step's output |
| `▰` | accent / line | Context meter cells, filled / empty |

Avoided on purpose: `⚠` (renders as a double-width emoji in some terminals),
`⌕` (missing from many fonts), `⎿`, `┃`, `◉`, `◐`, `☑` (old, overloaded).

## 6. Keys

### 6.1 The grammar

| Key | Meaning everywhere |
|---|---|
| `↑` `↓` | Move |
| `enter` | Choose, confirm, send |
| `space` | Turn on or off (toggle rows only) |
| `←` `→` | Switch section or tab |
| `esc` | Back one level (see the ladder) |
| letters | Filter the list, in any sheet with a filter |
| `ctrl+s` | Save as default (sheets whose changes are session-only) |
| `ctrl+e` | Edit the focused item's details (e.g. a provider) |
| `ctrl+d` | Delete the focused item, always behind a confirmation |
| `ctrl+u` | Clear the input, or the field being edited |
| `ctrl+k` | Open the palette: commands, settings, skills, recent sessions |
| `ctrl+o` | Open the detail view of the last step (or the focused one) |
| `ctrl+c` | Stop the running turn; on an idle, empty input, press twice to quit |
| `ctrl+q` | Quit |

In the input only:

| Key | Meaning |
|---|---|
| `/` at the start | Commands (the palette, filtered to commands) |
| `@` | File picker |
| `!` at the start | Run a shell command yourself |
| `?` on an empty input | The keys sheet for this screen |
| `shift+tab` | Cycle the permission mode |
| `↑` `↓` | Prompt history |
| `shift+enter` | New line |
| `tab` | Complete a command or path |

In a question card (approval, confirmation): `↑↓` + `enter`, or the letter
shown next to each choice (`y`, `a`, `n`); `esc` = the safe choice (deny,
keep). Questions have no filter, so bare letters are allowed there and
nowhere else.

### 6.2 The esc ladder

`esc` does the first of these that applies, and nothing else:

1. Cancel the field being edited.
2. Close the detail view, the file picker, the palette or the sheet (one level:
   a sub-screen of a sheet goes back to its list).
3. Answer an open question with its safe choice.
4. Stop the running turn. Your typed text stays.
5. Nothing. `esc` never clears the input (that is `ctrl+u`).

### 6.3 Rules

- Letters filter; actions in a sheet use `ctrl+`. No bare-letter action in any
  list that can be filtered.
- Every key a screen accepts is on its hint row, in the grammar's words.
- Hint rows are generated from one keymap, never written by hand.

## 7. Layout

Live area, top to bottom (each part only when present):

1. The running step block (`⠋ Run …` and its `└` output).
2. The live line: `⠋ Working  14s · 3.1k tokens · esc stop`.
3. Queued messages: `↳ queued: …`.
4. The input box (rounded border, 1–8 text rows).
5. The hint row for the current context. Hidden while a sheet, palette or
   file picker is open: they carry their own keys row.
6. One sheet, palette or file picker (below the input).
7. The status line. Always, including with a sheet open.

Spacing, in cells:

- Content starts at column 2 (a 2-column gutter) and ends 2 columns before
  the right edge. Right-aligned meta ends there too.
- One blank row between blocks (a message, a group of steps, an answer, a
  notice). No blank rows inside a block.
- Borders are box-drawing characters (`BorderType::Rounded`), each one cell.
  A sheet has 1 column of inner padding.

Widths: ≥ 100 columns full; 60–99 compact (status line drops the profile,
steps shorten paths from the left with `…/`); < 60 minimal (status line is
mode · model short name · meter; hint rows keep their first and last keys).
Short terminals: a sheet grows to the whole live area and scrolls; forms
scroll with the focused field kept on screen.

## 8. Formats and wording

- **Durations**: `12ms` under 1 s, `1.2s` under 60 s, `2m 05s` after.
- **Tokens**: `312`, `1.8k`, `38k`, `1.2M`. Footer: `5.4s · 1.8k in · 312 out`.
- **Separators**: ` · ` between facts, `  ·  ` between key hints.
- **Paths**: relative to the workspace; shortened from the left (`…/slash/status.rs`).
- **Empty values**: exactly one of `default` (with the value when known:
  `60 seconds  default`), `not set`, or `set` (a secret). Secrets show `••••••••`.
- **Labels**: sentence case, no trailing colons, no snake_case.
- **Problems** follow one shape: glyph + title, one line of cause, then the keys
  that fix it.
- **Scope** is always stated on a sheet's title row: `applies to this session`
  or `saved to ~/.lulu/config.yaml`.

## 9. Components

### 9.1 Input

Rounded box in `line` (`hint` when focused). `❯ ` prompt in accent, then the
text; continuation rows indent 2. Placeholder `Ask Lulu anything` in hint. A
known `/command` at the start is shown in accent bold; an `@path` in accent.
While a turn runs, enter queues. Disabled (a question is open): placeholder
`Answer the question above to continue`, whole box at hint.

### 9.2 Hint row

One row under the input (or at the bottom of a sheet): `key action` pairs,
key in `text` bold, action in `hint`, separated by `  ·  `. Generated from the
keymap for the current context.

### 9.3 Status line

`● mode  ·  model  ·  effort level  ·  profile name` on the left, the context
meter `▰▰▰▰▰▰▰▰▰▰  42%` on the right (10 cells: the used share in accent, the
rest in `line`). The mode dot is `ok` for default, `info`
for auto, `warn` for bypass (and the word is `warn` too in bypass). The meter
turns `warn` at 80%. Always visible.

### 9.4 Your message

Every line prefixed `▌ ` in accent; full text, never cut to one row. More than
6 lines: the first 5, then `▌ … N more lines`.

### 9.5 Reasoning

Folded by default: `◇ Thought for 3s  ▸` in hint. `ctrl+o` shows it in the
detail view. While live: `◇ Thinking…`.

### 9.6 Step

One row: status glyph, verb (bold, padded to 8), target (muted), then on the
right its meta (hint). Verbs: `Read`, `Search`, `Edit`, `Create`, `Run`,
`Fetch`, `Browse`, `Ask` (MCP tools use their tool name). Meta: size and time
(`112 lines · 12ms`, `4 matches · 8ms`, `12 passed · 6.2s`).

- Three or more consecutive reads or searches fold into one row:
  `✓ Read  3 files  ▸   31ms`.
- `└` output rows only for `Run` while it runs (last line) or when it
  failed (last 3 lines), and for any failed step (its error).
- Slash-command results are never steps; they are notices (§9.9).

### 9.7 Edit and diff

The step row (`Edit` or `Create`) with `+N −M` counts in ok and err, then the
diff:

- Row = line number (hint, right-aligned in 5 cells), sign cell (`+`/`−` bold
  in `sign_add`/`sign_del`, blank for context), the code with syntax colours.
- Added rows have `diff_add` background, removed rows `diff_del`, context
  rows none. Inside a changed line pair, the changed words get
  `diff_add_word` / `diff_del_word`.
- A hunk header `⋯ fn name · lines 38–43` in hint when the hunk does not start
  at line 1.
- Folded after 12 rows: `… N more lines  ctrl+o`. A new file shows its first 3
  rows.

### 9.8 Assistant text

Markdown, streamed live as it arrives (today it only lands when the block
closes). Inline code in accent on `accent_soft`. Lists with `•` in hint.
Fenced code with syntax colours. After the answer, the turn footer in hint.

### 9.9 Notice

`→ ` + one line in muted: `→ Permission mode is bypass for this session`,
`→ Compacted 42 turns, 38k → 6k tokens`, `→ Saved as default: effort high`.

### 9.10 Problem states

| State | Shape |
|---|---|
| Incomplete turn | `▲ Stopped before finishing` (warn, bold) · cause · `enter resume · /retry start over · /model try another model` |
| Error | `✗ Model server unreachable` (err, bold) · cause · keys |
| Stopped by you | `⊘ Stopped by you after 12s` (hint) |
| Draft rejected | `↻ Draft rejected by grounding: <reason>  ▸` (hint) |

### 9.11 Question card

Approvals and confirmations. Rounded border in `warn`; title `⊘ Run a
command?` (warn bold) with the reason on the right in hint; a preview
(`$ command` bold, `in <dir>` hint; or a diff for edits); then choices, each
a row with its letter on the right. Approval choices: `Allow once` (y),
`Allow <program> for this session` (a), `Deny, and tell Lulu why` (n).
Confirmations: `enter delete · esc keep`. Destructive actions always ask.

### 9.12 Sheet

The one component for every setting, picker and list.

```
╭──────────────────────────────────────────────────────────────╮
│ Title   scope                                  right action  │  title row
│                                                              │
│ Tab   Tab   Active tab   Tab                                 │  optional
│ filter  type to narrow the list                              │  optional
│ Group                                                        │  optional
│  › focused row                                    value      │  raised bg
│    row                                            value      │
│ Detail line for the focused row                              │  hint
│ ↑↓ move  ·  enter use  ·  ←→ section  ·  esc close           │  hint row
╰──────────────────────────────────────────────────────────────╯
```

Row kinds, one rendering each:

| Kind | Value column | Keys |
|---|---|---|
| Choice (one of) | `●` chosen / `○` other, before the label | enter chooses |
| Toggle | `on` (ok) / `off` (hint) | space toggles |
| Value | the value, or a §8 empty word | enter edits inline |
| Link | current value + `▸` | enter opens a sub-screen |
| Action | label only; destructive ones in err | enter runs (destructive: asks) |
| Locked | `locked` (hint, italic) | none; skipped by the cursor |

Editing a value: the value becomes a field (underlined, caret in accent), the
hint row becomes `enter save the field · esc cancel the edit · ctrl+u clear
the field`. Enter saves and moves to the next row.

The sheet scrolls with the focused row kept on screen. Heights: up to 60% of
the screen, or the whole live area on short terminals.

### 9.13 Palette

A sheet without a title, opened by `ctrl+k` (everything) or `/` at the start
of the input (commands first). Groups: Commands, Settings (every settings row
as `Tab › Row` with its value), Skills, Recent sessions. Fuzzy match; the typed
part is bold. Keys: `↑↓ move · enter run · tab complete · esc close`.

### 9.14 File picker

A sheet titled `Files` with the workspace path, opened by `@`. Folders end in
`/` with `folder` on the right. Keys: `↑↓ move · tab insert · enter insert and
keep typing · esc close`.

### 9.15 Detail view

Full screen (alternate screen). Title row: the step row plus `step 3 of 7` on
the right; a rule; the full content (diff, output, reasoning); a rule; the
hint row `↑↓ scroll · ←→ previous or next step · / search · y copy · esc back
to the conversation`; the status line.

### 9.16 Welcome

Replaces the block-art banner: `lulu` (accent bold) + version; workspace ·
branch · languages; Model / Mode / Effort / Guide rows; up to 3 recent
sessions with age and turn count; the hint `/resume open a recent session`.

## 10. Commands

Canonical names; old names stay as aliases.

| Command | Opens or does |
|---|---|
| `/model [provider:id]` | Settings › Model; with an argument, sets it (notice) |
| `/mode [default\|auto\|bypass] [--save]` | Settings › Permissions; alias `/permissions` |
| `/effort [level] [--save]` | Settings › Effort; alias `/thinking` |
| `/profile [name] [--save]` | Settings › Profile |
| `/settings` | Settings, last tab used |
| `/capabilities` | Settings › Capabilities |
| `/mcp`, `/browser`, `/ddg`, `/exa`, `/tavily` | Settings › Integrations, that row focused |
| `/logger`, `/telemetry` | Settings › Logs |
| `/resume [id]` | Sessions sheet (enter load, ctrl+d delete); aliases `/session`, `/sessions` |
| `/skills` | Skills sheet (trust, untrust, reload) |
| `/context` | Context sheet (read-only) |
| `/status` | Status sheet (read-only) |
| `/keys` | Keys sheet; aliases `/help`, `?` on an empty input |
| `/clear`, `/compact`, `/copy`, `/retry`, `/exit` (`/quit`) | Act, then a notice |

Settings tabs: Model · Permissions · Effort · Profile · Capabilities ·
Integrations · Logs. The keys sheet and the palette read command metadata
from the catalog; no hand-kept lists.

## 11. Screens

Every screen in `mockups/` (dark and light):

| Mockup | Shows |
|---|---|
| `system` | Principles, tokens, glyphs, keys, components |
| `welcome` | First screen |
| `working` | A turn in progress: steps, a diff, a run, the live line, a queued message |
| `done` | A finished turn: answer, footer, a follow-up |
| `diffs` | Diff rules: word emphasis, hunk header, a new file folded |
| `approval` | An inline question card |
| `palette` | The palette over `/mo` |
| `model` | The model sheet with provider tabs |
| `settings` | The settings sheet, Capabilities tab |
| `form` | Editing a value in a sheet (an MCP server) |
| `files` | The `@` file picker |
| `detail` | The `ctrl+o` detail view |
| `states` | Problem states, notices, a delete confirmation |
| `narrow` | 80 × 24 |

The mockups are drawn in a browser, so they are a little smoother than a
terminal: half-row gaps become 0 or 1 row, borders are one cell, the font and
line height are the user's. Everything in them maps to a ratatui primitive.

## 12. What replaces what

| Today | Becomes |
|---|---|
| `theme.rs` constants, and colours in `turn/render.rs`, `turn/diff_render.rs`, `markdown/highlighter.rs`, `tui/status.rs` | One `Theme` built from `tokens.json` |
| 15 panels in `panels/`, `panels/chrome/*`, 5 edit-buffer state machines, 3 scroll implementations, 4 hint-row renderers | One `Sheet` widget, one field editor, one scroller, one hint row |
| `tui/palette.rs` + `tui/file_picker_overlay.rs` | The palette and file picker as sheets |
| Inline approval prompt in `tui/mod.rs` | The question card |
| Slash results as fake tool rows (`slash/feedback.rs`) | Notices |
| Status bar hidden with a panel open | Always shown |
| `Esc` clears the input (`events/keys.rs`) | The esc ladder |
| Block-art banner (`runtime/banner.rs`) | The welcome block |
| `ctrl+r` expands reasoning in scrollback | `ctrl+o` detail view |

## 13. New work this design needs

These do not exist today; each has a roadmap PR:

1. Theme detection (OSC 11), colour-depth detection, `NO_COLOR`.
2. Session allow-rules in the permission capability (`Allow <program> for this
   session`), stored per session in `SessionState`.
3. Word-level diff inside changed line pairs.
4. Live streaming of assistant text into the live area.
5. The detail view (alternate screen) with step navigation.
6. `/resume`, `/effort`, `/mode`, `/keys`, `/settings` names and aliases.
7. Settings tabs over all existing panels.
