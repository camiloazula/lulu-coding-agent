# The TUI design ("calm terminal")

This is the design the `lulu` terminal UI follows: the rules every screen
keeps. Code comments cite it by section ("design spec §9.12"). Where the
code is the authority it is named: colours in `clients/cli/src/theme/`,
glyphs in `glyph.rs`, value formats in `format.rs`, keys, hint rows and the
status row's slot in `keymap.rs`, the status row in `tui/status_row.rs`, the one list component in `panels/sheet.rs`. Every screen of
§11 has a golden render test (`panels/render_tests/screens_tests.rs`); a
change to what the TUI draws changes this file, the code and those goldens
together. Paths below are under `clients/cli/src/`. How an editor sees the
same turn over ACP is in `acp.md`; the words both clients say (durations,
token counts, the footer, a step's size and failure rows, the problem
titles) live in `agent::present`, which `format.rs` re-exports.

## 1. Goals

1. Stand next to Zed, Claude Code and Codex without looking dated.
2. The next action is always on screen.
3. Every screen follows the same few rules.

## 2. Model: inline, not fullscreen

- Finished content (your messages, finished steps, diffs, answers, notices)
  is printed into the terminal's own scrollback with `insert_before`, and
  never redrawn except by the reflow on resize, or to take back a rejected
  draft (§9.8) or a repeating reply's loop (§9.9).
- The **live area** at the bottom is the inline viewport, redrawn every
  frame: the running step, streaming text, the live line, the input box
  with its status row, or one sheet, palette or file picker in that row's
  place. It holds only what is not printed yet, so no row is in both.
- **One temporary full-screen view**: `ctrl+o` (or `/expand`) opens the
  detail view on the alternate screen (§9.15); `esc` returns to the inline
  area intact.

Native scrolling, selection, copy and search keep working, the conversation
stays on screen after exit, and tmux and SSH behave. Nothing printed takes a
focus, so folding in place is the detail view's job.

## 3. Principles

1. **One column.** Chrome stays at the edges: one box, the input with its
   status row.
2. **Detail on demand.** Each step is one row; output, long diffs and
   reasoning open with `ctrl+o`.
3. **One sheet.** Every setting, picker and list is a `Sheet`, with the same
   title row, filter, rows and keys.
4. **One key grammar** (§6), everywhere.
5. **One glyph, one meaning** (§5). Colour always comes with a glyph or a
   word, so `NO_COLOR` loses nothing.
6. **State stays visible.** Mode, model, reasoning and context never leave
   the status row; every change says where it goes (this session, or saved).

## 4. Tokens

Every colour is a token of `theme/`; nothing else constructs a
`Color::Rgb` or `Color::Indexed` (a test enforces it; the screenshot
rasteriser is the one exception). `theme/colours.rs` holds each token's
value, dark and light, 24-bit and 256-colour, and the colour-blind diff set.

| Token | Role |
|---|---|
| `bg` | Never painted: the terminal's own background (`Color::Reset`). Kept for contrast and the README visuals. |
| `surface` | Not painted: a sheet, the palette and the file picker draw only their rounded border on the terminal's background, like the input box (a cell grid cannot fill a rounded box cleanly). The token stays in the theme. |
| `raised` | The focused row in any list, a question's focused choice |
| `line` | The border of every box that does not have the keyboard (input box, sheet, palette, file picker), the input box's rule, the rule under a sheet's filter, the `│` between the status row's provider and model |
| `text` | Labels, typed text, keys in hint rows and in the status row's slot |
| `muted` | Secondary text: paths, descriptions, notices, inactive tabs, the status row's facts |
| `hint` | Tertiary text: meta on the right, hint actions, placeholders, group headings, the status row's `✻` and `♙`; the border of the one box that has the keyboard |
| `accent` | Lulu orange (`#FF7033` dark, `#B63C0A` light): `❯`, `▌`, `›`, `⠋`, `⊙`, the active tab, the meter's ring |
| `accent_soft` | Background of inline code and search matches |
| `glint` | The light that crosses the live line's word (§7): a pale orange over `accent` (`#FFC6A8` dark, `#F2905E` light, where `text` is near-black and would read as a shadow) |
| `axon_mid` / `axon_far` | The welcome neuron's axon as it fades (§9.16): the `accent` mixed over `bg` at 70% and 45%, `#B75329` and `#7A3B21` dark, `#CB7551` and `#DCA58C` light |
| `ok` / `warn` / `err` | Done, needs attention, failed |
| `mode_manual` / `mode_auto` / `mode_bypass` | The permission mode's icon and word (§9.3): green `#B5D46A`, blue `#5B9CFF`, red `#FF5C5C` dark; `#5E7F12`, `#2563EB`, `#D92D20` light |
| `tag_path` | An `@path` you typed (§9.1): the `syn_number` periwinkle, `#86AAF5` dark, `#1E4ED0` light |
| `chip_image` | An `[Image #N]` chip: the `syn_function` peach, `#F2C4A2` dark, `#7A3514` light, in the accent's family |
| `chip_paste` | A `[Pasted text #N · …]` chip: a teal at the family's saturation, `#7FCFC8` dark, `#146E68` light |
| `diff_*`, `sign_*` | Row and word tints and the sign cell, derived from `ok` and `err` (§9.7) |
| `syn_*` | Syntax colours for code and diffs |

Assistant prose is drawn in the terminal's own foreground.

**Focus**: the one box in the live area that has the keyboard draws its
border in `hint`; every other box draws `line` (`tui/focus.rs` decides,
`Theme::border` colours); the input box's rule is part of its border and
takes the same colour. Accent never borders a box: it stays on the
markers (`›`, the active tab, `❯`, the meter). The question card's `warn`
border asks for attention and is not focus.

- **Theme**: `ui.theme: auto | dark | light` (default `auto`). `auto` asks
  the terminal for its background (OSC 11, 100 ms; skipped when stdout is
  not a terminal) and picks light above 0.5 luminance; no reply is dark.
  `ui.*` is read at start-up only.
- **Depth**: `COLORTERM` of `truecolor` or `24bit` uses the 24-bit values,
  anything else the 256-colour ones, `NO_COLOR` none. In 256-colour dark
  mode diff rows are not tinted; only changed words are.
- **Diff palette**: `ui.diff_palette: standard | colour-blind-safe` swaps
  the diff pair for blue (added) and orange (removed); the `+N −M` counts
  stay `ok` and `err`.
- **Modifiers**: bold for verbs, titles, the focused choice or label and
  keys; italic for comments and `locked`; underline for the active tab and
  a field being edited; strikethrough for `~~text~~`. Never `DIM`, blink or
  reverse video.
- **Cursor**: the one thing that blinks. Lulu draws with the terminal's
  own cursor, set at start-up to a blinking block in `accent` (DECSCUSR 1,
  and OSC 12 with the accent's 24-bit value at either depth; under
  `NO_COLOR` the shape only), sent again on entering and leaving the
  detail view, and given back (DECSCUSR 0, OSC 112) on every way out:
  quit, a signal, a panic. Only on a terminal; a pipe keeps its own.
  A terminal restarts the blink whenever the cursor is shown or moved, so
  a frame that writes no cell and keeps it in place sends nothing for it:
  idle at the prompt, it keeps blinking. A frame is one write: the cells,
  with any viewport change or lines printed into scrollback queued before
  them, then the cursor moved into place and shown, sent together
  (`InlineTerminal::send`). A terminal that paints between writes (Windows
  ConPTY does) would otherwise show the cursor on the cell being written,
  or gone while it is, twelve times a second while text streams. The
  cursor is hidden before the cells and shown after them, so a write too
  large for one send still never shows it travelling.
- **Progress**: the terminal's own progress bar (OSC 9;4), which shows on
  the tab or the taskbar while the window is behind another. A running turn
  is indeterminate; a question waiting for you is paused and full; a turn
  that failed is red for 5 s, then off. A cancel, a denied approval and an
  idle prompt show nothing. What it shows, and for how long a failure does, is
  the SDK's rule (`agent::turn::Signaller`, beside `Activity`), the one the
  app's running line over its content reads too ([app.md](app.md) §7); the
  terminal keeps the bytes, the terminals it writes to and the keep-alive.
  Lulu writes it only to the terminals on its allow-list (Ghostty 1.2+, iTerm2
  3.6.6+, WezTerm, Windows Terminal, ConEmu, tmux 3.7+ and a few more) and
  never when stdout is not a terminal, so an older iTerm2 reads nothing as a
  notification. It is sent again each second, as a terminal drops a bar that
  is not renewed, and it is cleared on every way out: quit, a signal, a panic
  and a drop. The bar is outside the cell grid, so no golden screen shows it.

## 5. Glyphs

One meaning each (`glyph::Glyph`); a test fails if a status glyph is
written as a literal elsewhere. Two symbols serve two variants, each always
beside what tells it apart: `●` the chosen option and the meter's full ring,
`○` an option not chosen and the meter's empty ring, the ring always beside
its figure. `▲` is attention only: a turn stopped early.

| Glyph | Colour | Meaning |
|---|---|---|
| `❯` | accent | The input prompt |
| `▌` | accent | Your message (every line of it) |
| `✻` | hint | The model's reasoning: folded (`▸`), live, and the reasoning on the status row (§9.3) |
| `♙` | hint | The profile, on the status row |
| `!` | err | A provider that does not work, after its name on the status row |
| `✓` | ok | Step done |
| `⠋` (braille spinner) | accent | The live line (what the turn does now), or an aside waiting |
| `⊙` | accent | Step running; still, with `running 4s` beside it |
| `✗` | err | Failed, followed by a cause and the next step |
| `⊘` | warn / hint | A question waiting on you (warn), or stopped by you (hint) |
| `▲` | warn | Attention: turn stopped before finishing |
| `↻` | hint | Draft rejected and retried |
| `→` | muted | A notice from Lulu |
| `›` | accent | The focused row in any list |
| `●` / `○` | accent / hint | Choose-one lists: the chosen option / the others |
| `▸` / `▾` | hint | Folded / unfolded |
| `└` | hint | A step's output |
| `↳` | hint | A queued message |
| `○` `◔` `◑` `◕` `●` | accent (warn near the limit) | The context meter's ring by the used share, before its figure: empty at 0%, a quarter up to 37%, a half to 62%, three quarters to 87%, full from 88% |
| `‖` | mode_manual | Permission mode `manual`, before its word |
| `ϟ` | mode_auto | Permission mode `auto`, before its word |
| `»` | mode_bypass | Permission mode `bypass` (no checks), before its word |

Not used: `⚠` (double width in some terminals), `⌕`, `⎿`, `┃`, `◉`, `◐`,
`☑`. Toggles say `on`, `off`, `mixed` or `locked` in words.

## 6. Keys

### 6.1 The grammar

| Key | Meaning everywhere |
|---|---|
| `↑` `↓` | Move |
| `enter` | Choose, confirm, send, toggle (turn on or off): the one key that acts on the focused row, whatever its kind |
| `←` `→` | Switch tab or section; inside a field's text, move its caret (below) |
| `esc` | Back one level (§6.2) |
| letters | Filter the list, in any sheet with a filter (`space` too) |
| `ctrl+e` | Edit the focused item's details (a provider) |
| `ctrl+d` | Delete the focused item, always after a question |
| `ctrl+u` | Clear the field being edited |
| `ctrl+r` | Show or hide the text typed into a secret field (an API key), for this edit only |
| `ctrl+o` | The detail view of the last step (`/expand`); offered in the status row's slot (§9.3) as `ctrl+o expand` when there is a step, unbound in the input when there is none |
| `ctrl+c` | Clear the input when it holds text (the turn goes on); else stop the running turn; on an idle, empty input, twice to quit |
| `ctrl+l` | Clear the screen and nothing else: the typed text and its attachments stay (input and file picker) |
| `ctrl+q` | Quit |

In the input only: `/` at the start (commands, the palette filtered to
them), `ctrl+k` (the palette: commands, settings, skills, recent sessions),
`@` (file picker), `!` at the start (your own shell command), `?` on an empty
input (the keys sheet, `/keys`), `shift+tab` (cycle the permission mode),
`↑` `↓` (prompt history), `shift+enter` (new line), `tab` (complete a
command or path), `ctrl+a` and `ctrl+e` (the caret to the start or end of
the line: typing keys, so no hint shows them; the keys sheet lists them
under Input). After a problem, `enter` on the empty idle input resumes
or tries again (§9.10) until a turn starts.

Every one-line field types the same way (`agent::field`): the input, a
sheet's filter, a sheet's field being edited (§9.12) and the detail view's
search (§9.15). Typing inserts at the caret, `backspace` and `delete` remove
on either side of it, `←` `→` move it, `ctrl+a` and `ctrl+e` take it to the
ends, `ctrl+u` clears the field, a paste lands at the caret, and a text
wider than its row scrolls so the caret stays on screen. In a sheet with
sections, `←` `→` move through the filter's text and switch the section
from its ends, so an empty filter switches at once. A list sheet that offers
`ctrl+e` (edit provider) keeps it for that: its filter does not take `ctrl+e` as
the end of the line, a field being edited does. The keys sheet lists the caret
keys under Input, Sheets and Detail view.

In a question card: `↑↓` and `enter`, or the letter on each choice (`y`,
`a`, `n`); `esc` is the safe choice (deny, keep). Questions have no filter,
so bare letters act there and nowhere else. The detail view: `↑↓` scroll,
`←→` step, `/` search, `y` copy, `esc` back.

### 6.2 The esc ladder

`esc` does the first of these that applies (`events::key_events::escape_step`):

1. Cancel the field being edited.
2. Close the detail view, the file picker, the palette or the sheet (one
   level: a sub-screen goes back to its list).
3. Answer an open question with its safe choice.
4. Leave the shell card's runs out (§9.18), then close the aside card
   (§9.17). The turn goes on.
5. Stop the `!cmd` runs going (§9.18). The turn goes on. A command is
   smaller than a turn, so with both running one `esc` stops the command and
   the next stops the turn: a press never loses a turn by accident. Between
   turns `esc` stops the command alone. The live line says `esc stop`
   while a turn runs; between turns the status row's slot says it for the
   command.
6. Stop the running turn. Your typed text stays.
7. Clear the input, on the second press in a row within two seconds: the
   first only arms it (the status row's slot says `press esc again to clear`),
   and any other key disarms it. The keys sheet lists `esc esc/ctrl+c
   clear`.
8. Nothing.

### 6.3 Rules

- Letters filter; sheet actions use `ctrl+`. No bare-letter action in any
  list that can be filtered.
- Every key shown (the hint row, the status row's slot, a keys row) is
  accepted, and every key the input accepts is on the keys sheet (`?`,
  `panels/keys.rs`, which lists every key of the keymap): a test walks each
  context for each half. A sheet, the file picker, a question and a card
  keep a keys row that holds every key they accept. The app keys (`ctrl+q`,
  `ctrl+c`, `ctrl+l`, `ctrl+k`; `ctrl+o` in the file picker) are listed on
  the keys sheet.
- One action, one word: `ctrl+o` is `expand` in the slot, the keys sheet
  and a diff's fold row.
- The hint row, the slot and the keys rows come from the keymap
  (`keymap::hint_line`, `Keymap::slot`), never by hand.

## 7. Layout

The live area, top to bottom, each part only when present:

1. The running step (`⊙ Run …`) and held reads or searches (§9.6). A step
   that streamed text pushed out of the active block stays here, running,
   and is printed once, when it settles.
2. Assistant text being written (§9.8), or reasoning: `✻ Thinking…` and
   its last rows (§9.5); then the call the model is writing (§9.6).
3. The live line: `⠋ Reading  14s · 3.1k tokens · esc stop` (`esc stop`
   only while `esc` would stop). Its word is what the turn does now
   (`app::Phase`), set by the last event that proves it and never guessed
   from time or tokens:

   | Word | When |
   |---|---|
   | `Reading` | a request is sent and nothing of its reply has come back (the engine reads it: on a local model, most of the wait); again once the last tool running ended (its result ends the next request, and the step row above names it), and after a rejected draft, a thinking cut-off or a compaction inside the turn |
   | `Thinking` | reasoning streams |
   | `Writing` | answer text streams (whitespace alone keeps it, and otherwise reads `Working`: it ends a thought or the read without showing text) |
   | `Calling` | the model writes a tool call, its arguments still streaming (`ToolCalling`); also a reply that began and went quiet for 10 s (`StreamQuiet`, `agent::turn::Phase::Quiet`), whatever it was doing, with the quiet row under what was written (§9.6). Never entered from `Reading` |
   | `Running` | a tool runs; also while it waits on an approval |
   | `Compacting` | the conversation is being compacted |
   | a hook's word | a plugin's hook has run past 300 ms (`HookRunning`): its `status_message`, or `<plugin> · <hook>`, until it ends, then the word the turn had (`agent::turn::Phase::Hook`) |
   | `Working` | anything else: a reply is over and no event yet says what follows |

   A gauge (`UsageUpdate`) changes nothing: a call being written stays
   `Calling` until the reply is over (its `ContextUsage`). No generation
   rate: OpenAI-compatible engines report their tokens only when a reply
   ends, so a rate while it streams would be a guess.

   The word is bold `accent`, and a light crosses it while lulu works: a
   band of 3 cells (`GLINT_CELLS`) in bold `glint` enters on the left one
   cell a frame (`FRAME_MS`, 80 ms, the spinner's and the redraw's
   clock), leaves on the right, then the word rests 15 frames
   (`GLINT_PAUSE_FRAMES`) before the next sweep. A new word starts a fresh
   sweep; the same word carries it on. While an approval waits on you the
   light is gone and the word is still: a still word is your move. Under
   `NO_COLOR` nothing is painted, so the bold word alone remains.
4. A question card (§9.11) and its keys.
5. The shell card (§9.18), then the aside card (§9.17), each with its
   keys row, under a question when one is open.
6. Queued messages: `↳ …` (the words in `hint`, chips and tags in their
   colours, §9.1), then `… N more`. At most 100 wait
   (`agent::input::typed::QUEUE_CAP`); one more is not queued, and the notice says
   `Queue full (100 messages pending) — message not queued.`
7. The input box (rounded border): its text rows (1–8), a rule in the
   box's own border style (`├──┤`), and the status row (§9.3), or one
   open sheet, palette or file picker in the status row's place. The list
   keeps everything it draws but its own top and bottom borders: the box's
   rule and bottom border stand for them, and its sides are the box's. The
   status row is back when it closes. Nothing is drawn under the box.

Spacing, in cells: content starts at column 2 and ends 2 columns before the
right edge, right-aligned meta too. The input box's text and the status
row's facts start in that column, inside the border and one column of
padding (`input::BOX_SIDE`), and the meter ends at the same padding on the
right. One blank row between blocks, none inside one. Borders are
`BorderType::Rounded`; a sheet has one column of inner padding. Where a
design would leave half a row, the terminal leaves one blank row; a sheet's
rhythm is §9.12's.

Widths (`tui::WidthTier`): 100 columns and up full; 60–99 compact (the
status row drops the profile, a step's path is its folder and name,
`…/slash/status.rs`); under 60 minimal (the status row is the mode, the
model's short name and the meter). Narrower than its facts, the status row
gives up, in order, the hint slot, the profile, the provider, the
reasoning, then the model down to its short name (`agent::present::short_model_name`:
the last path component of its id, cut at its first `-` or `:`, so
`mlx-community/Qwen3-30B` is `Qwen3`; the app's tray uses it too); the mode's glyph and word are always kept, and an
armed second press (§9.3) is kept over the facts. Where even the short
name does not fit, the model is cut with an ellipsis (a provider that does
not work keeps its `!` after it, and with no room for any of the model, no
`!`: after the mode it would read as the mode being faulty), the armed
press's words are cut too, a full gap from the mode (and dropped under 10
cells), the meter is dropped under 4 cells rather than cut to a ring, the
mode stands whole and never beside an ellipsis, alone if need be, and the two
halves stay at least one cell apart. A hint row too narrow keeps its last
key, then its first.

Heights: a sheet takes at most 60% of the screen. When 60% cannot hold its
parts and five list rows the terminal is short for it, and it asks for all
its rows; the live area then gives it everything but the input box and its
status row. Short of rows the live area gives up, in order
(`tui::chrome::ChromeLayout::shrink_order`): the live block (the reasoning's tail
first, its oldest rows, then the block's top rows), a list above its least
height, blank rows and the box's rule (which keeps no row),
queued messages, the shell card's
output rows (from their top), the aside card's answer rows, the live line, the input down to one row (it scrolls to its caret),
the list, then a question card down to its title and choices. A sheet
short of rows gives up its spacing before any row of its list, filter,
detail or hints: first the blank rows between its groups, then the blank
rows above the detail line, above the hint row, above the filter, under the
rule and under the title, then the rule; it keeps them all while its list
shows five of its rows (or all of them). Then its list shrinks, then the
detail line, tabs and title go; the filter (the cursor's row) goes last.
While text streams, the viewport stops two rows short of the screen
(`ROOM_ABOVE_LIVE_TEXT`).

## 8. Formats and wording

One formatter each (`format.rs`):

- **Durations**: `12ms` under 1 s, `1.2s` under 60 s (`14s` when whole),
  `2m 05s` after; rounded down.
- **Tokens**: `312`, `1.8k`, `38k`, `1.2M`. Turn footer: `5.4s · 1.8k in ·
  312 out`, after what the turn's work came to when it ran a step: `6 steps
  · +3 −3 · 24.8s · 6.1k in · 412 out` (the steps, then the lines its edits
  added and removed when there were any, then the time once;
  `agent::present::work_footer`, ACP's words too).
- **Separators**: ` · ` between facts inside a row (meta, footer, notices);
  `  ·  ` between the welcome's facts and between key hints; the status row's
  facts stand three spaces apart, with no separator glyph (§9.3).
- **Paths**: relative to the working directory, shortened from the left
  (`…/slash/status.rs`).
- **Empty values**: exactly one of `default` (with the value when known:
  `60 seconds  default`), `not set`, or `••••••••  set` (a secret); a
  provider that needs no key says `no key needed`; a key that cannot be kept
  says `keyring unavailable`; a key being written says `saving…` (§9.12).
- **Counts of models**: `1 model`, `12 models` (the connection test's answer).
- **Labels**: sentence case, no trailing colons, no snake_case.
- **Problems**: glyph and title, one line of cause, then the keys.
- **Scope** on every sheet's title row: `saved to ~/.lulu/config.yaml` (the
  Permissions, Effort and Profile sheets too: a choice there is saved as the
  default, so a new session starts with it), `saved to ~/.lulu/config.yaml · API keys in the OS
  keyring` (the sheets that hold a provider's key), `saved in
  ~/.lulu/sessions`, `read-only`, or a folder (`in ~/…`). `~/.lulu` is the
  Lulu home as `agent::StorageDirs::lulu_home` has it: with `--home` or
  `LULU_HOME` it is that folder instead (`saved to /tmp/x/config.yaml`),
  shortened with `~` under the real home (`format::lulu_home_label`; a golden
  always reads `~/.lulu`). `/status` has a `home` row with the path, and a `Changed files` row in Capabilities (`none`, or `2 (1 modified, 1 added)`: the files this session's tools wrote, [sessions.md](sessions.md)).

## 9. Components

### 9.1 Input

Rounded box, full width with one column of padding: border `hint` while
it, or a sheet, the `/` palette or the `@` file picker open inside it, has
the keyboard; `line` under a question. With the palette or the file picker
open, typing still lands here, so the caret and the text's colours stay.
Under its text rows the box holds a rule and the status row (§9.3), or the
open list in its place (§7), and its border and rule share one colour.
The caret is the terminal cursor, a blinking `accent` block (§4 Cursor). `❯ ` in accent, continuation rows
indented 2; placeholder `Ask Lulu anything` in hint. While
a turn runs or a `/resume` load is pending, `enter` queues. A question disables it: placeholder `Answer
the question above to continue`, all `hint`, no caret, typed text kept.
Under a sheet the empty input shows no placeholder: typing goes to the sheet.

**Typed text has its colours**, the same wherever it is shown (`tui/typed.rs`):
the input, your message once sent (§9.4), the queued row (§7) and the aside
card's question (§9.17); the words take the surface's own colour.

| What you typed | Looks like | Colour |
|---|---|---|
| A known command | `/compact` at the start | `accent`, the verb bold |
| A shell command | `!cargo test -p lulu` at the start | `err`: the `!` and the command word bold, its arguments plain, to the end of the line |
| A path | `@src/main.rs`, an `@` starting a word | `tag_path` |
| An image chip | `[Image #2]` | `chip_image` |
| A paste chip | `[Pasted text #1 · 212 lines]` | `chip_paste` |

In the input a chip is coloured only while it is held: an image whose
attachment is still there, a paste whose text is, written exactly as the chip
was. Once sent, a chip is coloured by its shape: the composer that held it is
gone. Whether a leading `/word` is a known command is decided where the
command set is, at submit, and your message keeps that, so a reflow draws it
the same and a path like `/Users/me/shot.png` is never dressed as a command.

**A long paste is a chip.** A paste of more than 3 lines or 800 characters into
the input shows as `[Pasted text #1 · 212 lines]` (`· 4,100 chars` when it is
one line), in `chip_paste`, and is held apart. It is plain text in the
input: the caret moves through it, wraps with it and types around it, and the
number is the one `[Image #N]` counts with, so no two chips repeat. When the
message is sent, each chip is swapped in place for its text, in what the model
receives and in what `!cmd` or a `/command` is run with; your message in
scrollback (§9.4), the queued row and `↑` history keep the chip, and a chip
recalled from history still names its text. `backspace` after a chip, or
`delete` before it, removes all of it; any other edit inside it leaves plain
text, which is sent as it is. What kind of message it is (a command, a `!cmd`)
is decided by what you typed, not by the pasted text: the dispatcher splits
the verb from the typed text and puts the pastes back in the arguments only,
so a paste never picks the command. A short paste, a paste
into a sheet, the palette or the file picker, and a dropped image file (still
`[Image #N]`) are unchanged. There is no way to look at a paste before sending
it: you just pasted it.

### 9.2 Hint row

`key action` pairs, key in `text` bold, action in `hint`, separated by
`  ·  `, generated from the context's keymap (`keymap::hint_line`): the
keys row of a sheet, the palette, the file picker and a card. The input
has none: its keys are on the keys sheet (`?`), and the status row's slot
offers the one that matters (§9.3), `? keys` on an empty input, a new
session's too. Too narrow, a row keeps its first and last keys.

### 9.3 Status row

The last row of the input box, under a rule (`├──┤`, in the box's border
style, so it dims with the border under a question; on a short screen the
rule gives up its row, §7). An open sheet, palette or file picker takes its
place (§7):

```
╭──────────────────────────────────────────────────────────────────────────────────────────────────╮
│ ❯ Ask Lulu anything                                                                              │
├──────────────────────────────────────────────────────────────────────────────────────────────────┤
│ ϟ Auto   omlx │ Tiel-Coder-35B-A3B-MLX-oQ4e-MTP   ✻ On   ♙ Agents                   ? keys  ◔ 2% │
╰──────────────────────────────────────────────────────────────────────────────────────────────────╯
```

The facts start in the input text's column and the meter ends at the same
padding on the right (§7). The facts, left to right, three spaces apart (the
app's tray draws no `·`):

1. **The mode**, its glyph and its word (`Mode::title`), both in the mode's
   own token: `‖ Manual` in `mode_manual`, `ϟ Auto` in `mode_auto`,
   `» Bypass` in `mode_bypass`. Every width tier keeps it whole, and under
   `NO_COLOR` the shapes still tell the modes apart.
2. **The provider and the model**: the selected model's provider name, a
   `│` in `line`, the model's id, both in `muted`. A provider that does not
   work is drawn in `err` followed by `!` in `err` (`omlx !`); when the row
   is too narrow for the provider's name the `!` stays, after the model.
   What does not work is the SDK's verdict on the config,
   `agent::settings::model_ops::provider_problem` (no protocol, no key to send). The
   TUI reads that alone; the app's tray reads it too, and also a failed
   model list, which the TUI keeps only inside the `/model` sheet. With no
   model configured there is no provider and the model slot reads `not set`
   in `hint`.
3. **The reasoning in brief** behind `✻` (in `hint`, the words in `muted`):
   `agent::reasoning_brief_shown`, the words the app's tray shows: `On`,
   `Off`, or the effort's title (`Low`, `Extra`); `Not set` with no model.
   A provider with neither an effort nor a thinking switch (its protocol
   cannot be resolved) shows nothing, not even the glyph. The long words
   (`Thinking: on · Effort: low`, `present::reasoning`) are what `/status`
   shows in its reasoning row (ACP's `/settings` shows them too).
4. **The profile** behind `♙`, its title in `muted` (`Agents`).

The mode's and the profile's titles and the reasoning's words start with a
capital, as the app's tray and an ACP editor's pickers show them. A value
that is not set is the SDK's `not set` (`Unset::NotSet`, lowercase, as the
app says it), so with no model the facts read
`ϟ Auto   not set   ✻ Not set   ♙ Agents`.

On the right end, the **hint slot** and the **meter**, two spaces apart. The
slot shows at most one key, read from the keymap (`Keymap::slot`, never
written by hand), in the hint row's style (key in `text` bold, action in
`hint`). It does not repeat a key the chrome draws elsewhere: not the live
line's `esc stop`, not a card's own keys row. The first that applies:

1. An armed second press, in bold `accent`, in the SDK's words both
   frontends use: `press esc again to clear` (a first `esc` on an idle
   input with text) or `press ctrl+c again to exit` (a first `ctrl+c` on an
   idle, empty input). The facts stay, narrowing first; the mode is never
   cut, so the words give up cells before it does.
2. Nothing while a list, a sheet, the file picker, a question or the detail
   view has the keyboard: they carry their own keys rows.
3. `esc stop`, for a `!cmd` going between turns. During a turn the live line
   says it (§7), and with the shell or aside card up `esc` is that card's
   (`skip`, `dismiss`), on its own keys row.
4. `ctrl+o expand`, while there is a step to open.
5. `? keys`, on an empty input.
6. Otherwise nothing.

Under typed text the slot shows `ctrl+o expand` with a step to open, `esc
stop` while a `!cmd` runs between turns, and otherwise nothing; on an empty
input of a session in use with nothing to open it is `? keys`.

The meter is one ring and the used share as a figure, `◔ 42%`: `○` at 0%,
`◔` above it up to 37%, `◑` from 38% to 62%, `◕` from 63% to 87%, `●` from
88%. The ring is in `accent` and the figure in `muted`; both turn `warn` at
`WindowPlan`'s proactive threshold: 80% of the window, or of an input limit
below it (an engine's, or one learned from an out-of-memory refusal), and
never past the input budget (the window less the reply, or the limit), so
75% at a 32k window; `/context`'s autocompact buffer is the window less the
compaction trigger of the same plan. The figure is rounded down, so it never
reads as the warning threshold before the meter turns `warn`, and the ring
follows the figure. The meter follows the turn: it moves after every model
response, to the request that response answered as the server counted it
(`docs/design/engines.md`, "Counting"), and between turns to the next
request, corrected the same way.

The detail view (§9.15) draws the same row bare, without a box, in the same
columns.

### 9.4 Your message

In full, each wrapped row behind `▌ ` in accent, in the colours the input drew
it in (§9.1: the command, a `!cmd`, each `@path` and chip; the words in
`text`). Over 6 rows: the first 5, then `… N more lines` in hint.

**Resume.** A loaded session (`/resume`, `lulu --session <id>`) prints its
last turns under the load's notice, each finished, so each is printed folded
the way every frontend folds one (`agent::turn::folds_work`): your message
as above, then its work as one row, `▸ 6 steps · +3 −3 · 24.8s` (`▸` in
hint, the words in muted, `+A` in ok and `−D` in err:
`agent::present::WorkFacts`), then the answer as a live answer prints
(§9.8), then the footer, its time and tokens alone since the row above says
the steps. Work of fewer than three rows prints its rows; the last turn, if
it ended in a problem, prints its steps and its problem block (§9.10); an
earlier turn that ended in one prints its work row and its problem block. A
`!cmd` saved into a message prints before it as the step it was live
(§9.18), never as your words. A turn whose steps the session kept no record
of (`sessions.md`) is your message and the answer, with no row, and one
notice over each run of such turns says so (`→ Saved without a record of
the steps: only what you said and what lulu answered.`). By default the last
10 turns are printed (`scrollback::resume::RESUME_TURNS`); the ones before
are one muted line above them, `… 12 earlier turns`. Every turn is read back
into the conversation, so `/copy`, `/copy N` and `ctrl+o` (§9.15) reach all of
them, the folded steps included. The rows are printed once, as they will
stay: nothing printed is folded later, and a reflow on resize prints the same
rows (§2).

### 9.5 Reasoning

Folded: `✻ Thought for 3s  ▸` in hint; `ctrl+o` shows it. Live: `✻
Thinking…` and, under it, the reasoning's last 3 rows (`REASONING_TAIL_ROWS`)
in hint, from column 4, blank lines skipped, so a slow model shows it is
working and what it weighs. They are live only: the settled block prints the
folded row, never the reasoning, and short of rows they go first (§7). A
call the model starts settles the thought then, not when the call runs.

### 9.6 Step

One row (`turn/step.rs`, `turn/render/tool.rs`): glyph, verb (bold, padded
to 8), target (muted), meta on the right (hint). A step reads as proper
English, never a tool id: every tool declares its label with its definition
(`model::ToolDisplay`: `#[tool(verb = "Map", target = …)]`, or `canonical`
for a `ToolIdentity`, whose `display` holds the label), a one-word verb in
sentence case and the rule that takes its target from the call's arguments.
`ToolStart` carries it, so the TUI, ACP and the detail view say the same.

| Tool | Step |
|---|---|
| `read`, `write`, `edit` | `Read`, `Create`, `Edit` + the path |
| `bash`, `!cmd` | `Run` + the command's first line |
| `wait`, `stop` | `Wait for <command>`; `Stop <command>`: the command of the session's one job, as a `Run` row's headline reads it and cut by width the same way (`capabilities_core::job_label`, asked as the call starts); `Wait for the background job` and `Stop the background job` when there is no job to name |
| `text_search`, `ast_search` | `Search` + `"pattern"` (` in <path>`) |
| `repo_map`, `detect_languages` | `Map` + the folder; `Detect languages` |
| `web_search`, `web_fetch` | `Search web: <query>`; `Fetch` + host and path |
| `search_tools`, `use_skill` | `Load tools: <query>`; `Use <name> skill` |
| `describe_image`, `history_lookup` | `Describe` + the path; `Recall` + the kind and, when it has one, the value (`file src/lib.rs`) |
| `mcp_*` | `List MCP tools on <server>`, `Read <uri> on <server>`, `Get prompt <name> on <server>` |
| an MCP server's tool | its name made readable (`search_issues` → `Search issues`) + `<server>: <main argument>` |

The project root (a path of `.` or nothing) reads `project`; other paths
follow §8. A URL drops its scheme. A tool that declares nothing (a call to a
tool that does not exist) shows its name made readable. Meta is the
result's size and time (`112 lines · 12ms`, `4 matches · 8ms`, a failed
run's `exit 101`); running, `running 4s`. Short of room the meta goes.

A failed run's `exit` is the stage that failed, not the last one's, when a
pipeline's earlier stage did (`pipe_status` in the result, `present::size`):
the first stage that exited 2 or more, else the first non-zero one, a broken
pipe (141, `grep … | head`) and a search's 1 (nothing matched) skipped when a
real failure is there. A row that failed though the line exited 0, which is a
search failing behind a stage that passed, reads `search failed (exit 2)`, not
`exit 0`.

- While the model writes a call to one of lulu's own tools (its arguments
  still streaming: for an edit or a write, most of the reply), the live
  area shows it pending: `⊙ Edit    …    writing 4s`, the verb the tool
  declares and `…` for the target its arguments will give. Its `ToolStart`
  replaces it with the step's own row. It is never printed and never
  settles: the run may discard the call, and the next event clears it. A
  call lulu cannot name before its arguments (an MCP tool, a tool that does
  not exist, a name split across chunks) has no pending row; the live line
  says `Calling`. A server that sends a call whole once it is written gives
  no event while it is written, and one that sends the name first shows the
  row while the arguments stream; lulu tells them apart by what arrives,
  never by who sends it. Where a reply that has begun then delivers nothing
  for 10 s (`AgentEvent::StreamQuiet`, sent once per quiet stretch), the
  live area shows the quiet row: `⊙ Call    writing a tool call, no output
  yet    14s`, the words `present::QUIET_CALL` where a target would be, and
  the time since the last output on the right. The live line says `Calling`
  and its other facts stand. Output coming again (`StreamQuiet` with no
  time, sent before the output's own event) takes the row away, and so does
  any event that moves the turn on (a call's start, the reply's end). It
  is never printed. It never shows while the engine reads the request, before
  the first output: `Reading` is the word for that wait, however long, and
  the run's own silence limit (`stream_watchdog`, `engines.md`) is what ends a wait that is
  too long. The row takes the pending call's place, as that call is not
  named.

- Three or more reads (or searches) in a row fold into one row, `✓ Read
  3 files  ▸   31ms`; they wait in the live area while the run may add to
  them (`scrollback/fold.rs`).
- `└` rows only under a failure: a run's last 3 lines, else the error.
- A call lulu itself held back (`agent::Held`: the run's own guards and its
  weak-model gates, see `weak-model-guards.md`, "A call lulu held is shown as
  held") is no failure: the step is `→ Read src/main.rs  held by lulu`, the
  `→` muted (the notice glyph, not the cross), the verb bold text and the
  target muted as any step's are, and `held by lulu` in `hint` where the size
  and time go. One `└` row in `hint` under it gives lulu's line for that guard
  (`└ lulu held this call: it would return what the model already has`). The
  model's own text is not shown.
- A step settles without its own end when the user denies its call
  (`└ Denied by you`, at once, whichever of its start and its request
  arrived first), when the turn stops while it runs (`└ Stopped before it
  finished`), or when the turn finishes or ends incomplete with it still
  running (`└ Ended without a result`, above the footer or the problem); a
  start or an end that arrives for it later changes nothing. No step reads
  `running` once the turn is over. A deny stops the turn, so it settles
  every step still running with it, in the order they started: the denied
  one says it was denied, the others that they were stopped. They settle
  at the answer, before the stop lands: the turn is being stopped anyway,
  and a `ToolEnd` another call sends in the lag between the answer and the
  stop is dropped.
  `!cmd` keeps its whole output.
- Slash-command results are notices (§9.9), never steps.

### 9.7 Edit and diff

The step row in the call's own words (§9.6: `Edit`, or `Create` for a new
file; a `write` that replaced a file reads `Edit`, as its card asked) with
`+N −M` in ok and err, then the diff (`turn/diff_render.rs`), a block of its
own:

- A row is the number (hint, right-aligned), a sign cell (`+`/`−` bold in
  `sign_add`/`sign_del`, blank for context), the code in syntax colours
  (`text` for a language without them). One row of context each side.
- Added rows on `diff_add`, removed on `diff_del`, from the cell after the
  number to the right margin. In a changed line pair (the n-th removed with
  the n-th added) the changed words get `diff_add_word`/`diff_del_word`; a
  pair sharing no word is a replaced line.
- A hunk not starting at line 1 has a header in hint: `⋯ fn name · lines
  38–43` (`line 38` for one row; the nearest enclosing `fn`, `def`,
  `class`, `impl` … line), or `⋯ lines 38–43`.
- Folded after 12 rows (headers counted): `… N more lines  ctrl+o expand`
  (the hint's style). A new file shows its first 3 rows. The detail view
  shows the whole diff with 3 rows of context.

### 9.8 Assistant text

Markdown, streamed: a closed block is printed, the block being written is
drawn in the live area with the same render. Inline code in accent on
`accent_soft`; list bullets `•` in hint; fenced code in syntax colours.
After the answer, the turn footer in hint (§8): after a long turn it is the
row the reader is at, so it says what the work came to (`6 steps · +3 −3 ·
24.8s · 6.1k in · 412 out`) as well as the time and tokens; no row is folded
or reprinted for it. A rejected draft is never left
on screen: what it printed is taken back by a reflow and it becomes a `↻`
row. When the run stopped only one stream of a reply it had continued after
the length limit or asked again after (every stream the run stops names `draft_solid_bytes`,
with nothing before it when nothing came first), the row holds that stream's text and the
earlier part stays where it was shown, as text before the row; paragraphs
printed before the draft are not reprinted. `/copy` holds the earlier part and
the retry's text carries on from it. That earlier part is still provisional: a
rejection of the whole reply reaches back over it and over that row, and
collapses it with the rest. `/copy` holds the reply so far, across a thought or a notice.

### 9.9 Notice

`→ ` and one line in muted: `→ Saved as default: permission mode bypass` (every
choice of a mode, effort, thinking or profile is saved, and says so; while a
rebuild is in flight the session still switches and the save waits:
`→ Permission mode is bypass for this session; not saved while waiting for
model change`),
`→ Compacted 42 messages → 6` (after a turn, or inside one when a request
would otherwise be refused "context full": the saved conversation is
compacted once and the turn goes on; `→ Compacting the conversation to make
room` comes first, before the summary's model call; when the pass does not
make room, the turn ends in its problem, whose cause says it was tried or that
the request is still too large), `→ Saved as default:
effort high for openai`. A server that read far less of a request than was sent
(`PromptCut`, `present::prompt_cut`): `→ The server read 4k of 9.1k tokens
and dropped the rest; old tool output was shed to fit`. A model that thinks
past its limit is stopped (`ThinkingCut`, `present::thinking_cut`): `→ The
model thought for 2.5k tokens, past its 2k limit; turned thinking off for the
rest of this turn` (or `lowered the effort to high for the rest of this turn`).
A thought that begins to repeat itself is stopped the same way
(`ThinkingRepeat`, `present::thinking_repeat`): `→ The model's thinking began
to repeat itself after 1.2k tokens, about 300 of them the loop; asked again
without thinking` (`asked again at the medium effort` where the model has a
level below; a loop lowers only the next request). Where there is nothing to
lower (the engine has no level below this one and no off switch, or the request
already had it off) the run tells the model instead, and either notice ends `; stopped it and told the model to act
or answer` (`ThinkingRecovery::Told`); the second such stop in a row ends
`; stopped it and ended the turn` (`Ended`; so does the third stop in a turn
that lowered the reasoning) and the turn with the problem `Stopped before
finishing: its thinking was stopped repeatedly, for repeating itself or running
too long, and its last attempt made no call and gave no answer. Send a message to try again.`. A reply that begins to repeat itself is stopped (`RepeatCut`,
`present::repeat_cut`): `→ The reply began to repeat itself; it was stopped
and about 600 tokens of the loop dropped`; the loop that had streamed is taken
off the screen (printed paragraphs are reprinted without it), so the notice
stands for it, and `/copy` and the saved reply end before it. Errors from a command take the problem shape without keys.
A panel operation that settles in the background (MCP reloaded or
disconnected) prints its notice as soon as it settles, as a
system row and never a shell card, even if a turn has started since, like every
other system notice.

The boot's key notices (`agent::boot_keys`) are the first notices of the session,
above the first prompt, in the same muted `→ ` shape (nothing broke, so no
warn/problem shape). A config file that still holds an `api_key:` line under a
provider (the global file or the project's) gets one notice of its own,
naming the file and the providers. For a project's file: `` → `api_key` in
/work/repo/.lulu/config.yaml (Groq) is ignored; enter the key in /provider and
remove the line. `` (lulu never writes a project file.) For the global file,
which lulu saves: `` → `api_key` in /home/me/.lulu/config.yaml (Groq) is ignored: lulu
does not read it, and drops the line the next time it saves this file. Enter the
key in /provider. `` The start that announces the global line never saves that
file (it skips the defaults write), so the line is still there to copy. The path is
printed in full (it is the file, not a shorthand). Every boot notice leaves `main`
through one sanitiser, so none carries a terminal control byte whatever the
directory is called (in a path the character shows as `U+FFFD`, it is not removed, as in
`/status`; `lulu engine check` prints its report the same way, sanitised); a provider name that is not a valid name is left out. One-shot prints the same lines on stderr, never stdout.
A session whose sandbox is on but refuses every command (lulu run from a binary
inside its own workspace, a workspace that holds the home folder) adds one more,
at every start: `` → The sandbox is on, but commands cannot run: this program
runs from /work/lulu/target/debug/lulu, which its commands may write, so a
command could replace the program that sandboxes the next one. Run an installed
lulu (`cargo install --path clients/cli`), or one built outside the workspace.
See /security. ``
(`agent::commands::sandbox::start_notice`; [sandbox.md](sandbox.md)).
A project file that sets `telemetry.*` (only the user's global config may) adds one
notice in the same shape, naming the file and the keys: `→ /work/repo/.lulu/config.yaml
sets telemetry.endpoint, telemetry.capture_payloads, which lulu ignores: …`.
A project file that sets a capability setting a project may not set (one that names a
program, an address, a credential or a permission: `mcp.servers`, `permission.mode`, …;
`sanitizer.enabled` and `capabilities_active` too) adds one more,
in the same shape and sanitised: `→ … sets capabilities.mcp.servers, which lulu
ignores: a project may set only harmless settings; one that names a program,
an address, a credential or a permission, or that changes what a request says or costs,
which backend a query goes to or what lulu logs, is read from your own config file only.` (Never a
value; at most eight settings are named, then `and N more`.)
A project file that changes a global provider's `base_url` or `protocol`, turns
`allow_insecure_http` on, or names an `api_key_env` the user's config does not,
takes that provider's key away (the provider runs without one), and a provider
that had a key adds one notice naming the file, the provider and the settings:
`→ /work/repo/.lulu/config.yaml changes the base_url of Groq, so the key held for
Groq was not used. Set them in your own config file, or give this project a
provider of its own.` (A config reload that newly takes a key away says it once
in a system message, after the agent accepts the reloaded config.) A project's
`api_key_env` for a provider with no key to take (one the project adds) gets
`→ … sets api_key_env for Mine, which lulu ignores: which environment variable
becomes a key is set in your own config file only.` instead (a project's
`api_key_env` is never honoured), and an `api_key_env` in the user's own config
that is no usable variable name (or is a system variable such as `PATH`) adds
`→ api_key_env of Groq is not an environment variable name (letters, digits and
`_`, …), so it is ignored.` (the bad text itself is never shown).
A saved key whose keyring entry says it was entered for another address than the
provider has, or that is not in the format lulu writes, is not used, and adds
one notice per provider: `→ The saved key for Groq was entered for a different
address, so it was not used. Enter it again in /provider.` (`… is not in a format
lulu can read …` for the other; `… was written by a newer lulu … Update lulu, or
enter the key again in /provider.` for an entry a newer lulu wrote). Never the key
or what the entry holds.
A project file that sets a provider's `extra_body`, `engine`, `stream_watchdog` or `constrain_tools`, or a model's
`max_tokens`, `reasoning_budget`, `stop_sequences`, `context_window` or `stream_watchdog` (they change what a
request says or costs, or how long lulu waits on it) is named in the same notice as the capability settings, after them
(`→ … sets providers.Groq.extra_body, which lulu ignores: …`), never a value; the notice's
eight-name limit is shared, so a long list of capability keys pushes these into "and N more".
A project file that sets `system_prompt` (a full replacement of lulu's built-in text: only the
user's global config may) is named in the same notice (`→ … sets system_prompt, which lulu ignores: …`),
never its text; its `instructions` are not ignored, but added after the built-in text, framed as
untrusted workspace content like `AGENTS.md`.
A project file that sets a `capability_slots` pick (which backend a slot uses), a `tools:` entry lulu ignores (a name that is not a canonical tool, or an
`enabled: true` over the user's own switch-off: `tools.<name>`, `tools.<name>.enabled`) or a `logger` key is named in
that notice too (`→ … sets capability_slots.web-fetch, capabilities.io-local.sandbox, logger.capture_raw_streams, which lulu ignores: …`),
never a value; the user's own config chooses all of these. A project file that switches web search
off is not ignored but kept (web search is off for that project, whatever the user picked, from every plugin: [plugins.md](plugins.md#canonical-tools)), by its canonical
name (`tools: { web_search: { enabled: false } }`; a file that switches off a search backend's name under `capabilities`, such as `web-search-ddg`, counts too): one more line says so, from the same place (`→ <file> switches off
web_search for this project, so no plugin serves it here; your own config is
unchanged.`), shown by the TUI, ACP and one-shot mode like the ignored-settings notice.
An entry of the user's `projects:` that lulu cannot use (no name, no folders, a relative folder, a
primary an earlier entry already has; [projects.md](projects.md)) is skipped, with one notice each in
the same shape, sanitised, in `agent::commands::project::unusable`'s words: `→ Project "lulu" in your config is
skipped: it has no folders.` (`Project number 2 …` for one with no name). The TUI, ACP and one-shot
mode show it like the others.
The start's notices come in one order, written once in `agent::present::start_notices::gather`: the keys'
notices, then the working directory's project file's (telemetry, settings, a slot it switches off),
the unusable `projects:` entries, and telemetry that cannot export; a resumed session's notice and
then the sandbox's follow. Each goes through the sanitiser.

### 9.10 Problem states

Each a block of its own (`turn/render/problem.rs`):

| State | Shape |
|---|---|
| Incomplete turn | `▲ Stopped before finishing` (warn, bold) · cause (for a turn that ended on a report, the step limit or refused repeats, the cause is followed by `What it found so far is above; send a message to go on.`, the report being the turn's last text) · `enter resume · /retry start over · /model try another model` (a second stall: `Stopped again…`, no `enter resume`) |
| Error | `✗ The turn failed` (err, bold; `Lulu could not run the turn` from the session layer) · cause · `enter try again · /model change provider` |
| Server out of memory | `✗ The server ran out of memory` (err, bold) · the server's own words · `enter try again · /compact shrink the conversation · /model cap the context window`. A memory or capacity rejection (oMLX's prefill guard, an HTTP 507) is never read as a context overflow, never shed and resent |
| Stopped by you | `⊘ Stopped by you after 12s` (hint) |
| Draft rejected | `↻ Draft rejected by grounding: <reason>  ▸` (hint), beside the step before it |
| Agent stopped | `✗ The agent stopped unexpectedly` (err, bold) · cause · `/exit` |

### 9.11 Question card

Approvals and confirmations (`tui/question_card.rs`), in the content column.
Rounded border in `warn`; title by verb (`⊘ Run a command?`, `Edit a
file?`, `Create a file?`, `Use a skill?`, else the step's own words
(§9.6) as a question, `Describe shot.png?`, warn bold) with the mode's reason
on the right in hint; a preview (`$ command` bold and `in <dir>` in hint,
then, for a command the gate judged risky, a `warn` row for each finding,
`<reason> · <target>` (`deletes your home directory · ~`), the target only
where the finding has one; an edit or a new file as §9.7's diff, folded
after 6 rows; else one summary line); then the choices, the focused one bold on `raised`, each
with its letter on the right. Approval choices: `Allow once` (y), `Allow
<rule> for this session` (a; only when the call has a session rule, which a
risky command never has; a file call beyond the workspace does, keyed by
the folder), `Deny,
and tell Lulu why` (n, and `esc`: denies and stops the turn, so you type
the reason next). Keys under it: `↑↓ move · enter choose · esc deny`.
Confirmations (`⊘ Delete session 3fa2c1?` with its title in muted) carry
`enter delete · esc keep` inside. Every destructive action asks.

### 9.12 Sheet

The one component for every setting, picker and list (`panels/sheet.rs`;
under `panels/sheet/`, its row in `row.rs`, its heading in `heading.rs`, its
keys in `activity.rs`, and its drawing in `sheet_rows.rs`, with the list's
page and a row's cells beside it). A panel builds the rows and answers
`SheetEvent`s; the sheet owns focus, filter, the field editor, scrolling
and questions. Its rows, filter and focus are an `agent::input::sheet::List`,
where the filter's matching and the focus's rules are written. An open
sheet, a sub-screen included, has the keyboard. It opens inside the input
box in the status row's place (§7), so the box's rule and bottom border
stand for its own top and bottom borders; the box's border stays `hint`
(§4 Focus), `line` while a question has it. The box below is drawn with
its own borders for reference.

```
╭──────────────────────────────────────────────────────────────╮
│ Title   scope                                     esc close  │  title row
│                                                              │
│ Tab   Tab   Active tab   Tab                                 │  optional
│                                                              │
│ filter  type to narrow the list                              │  optional
│ ──────────────────────────────────────────────────────────── │  rule, line
│                                                              │
│ Group                                                        │  optional
│  › focused row      description                   value      │  raised bg
│    row              description                   value      │
│                                                              │
│ Group                                                        │
│    row              description                   value      │
│                                                              │
│ Detail line for the focused row                              │  hint
│                                                              │
│ ↑↓ move  ·  ←→ section  ·  enter use  ·  esc close           │  hint row
╰──────────────────────────────────────────────────────────────╯
```

The rhythm (the settings, model and form screens): the title row; a blank
row; the tabs; a blank row; the filter with a rule of `─` in `line` across
the content right under it; a blank row; the list, one blank row between
groups (and above a destructive action that follows other rows, the form's
`Delete this server`); a blank row; the detail line; a blank row; the hint
row. A sheet without a part keeps the rhythm for the parts it has: the
palette starts at its list (or its filter), and a sheet with nothing for
its detail line (the file picker) has its list, a blank row and its hint
row. A scrolled list never starts on a blank row. Short of rows, §7.

| Kind | Value column | Keys |
|---|---|---|
| Choice (one of) | `●` chosen / `○` other, before the label; a fact about the option on the right in hint (a provider's key) | enter chooses |
| Toggle | `on` (ok) / `off` (hint) | enter toggles, in place |
| Value | the value (and its unit), or a §8 empty word | enter edits inline |
| Link | current value + `▸` | enter opens a sub-screen |
| Action | label only; destructive ones in err | enter runs (destructive: asks) |
| Locked | `locked` (hint, italic) | none; skipped by the cursor |

- The filter matches label, description, keywords or group, any case, its
  text trimmed; space is filter text like a letter (`space` toggles
  nothing). The label column is at most 32 cells; a longer label overflows
  it. The filter row is
  `filter`, a space, the caret's cell, then the
  placeholder (`filter  type to narrow the list`), as the input is `❯ `,
  the caret's cell, its placeholder; typed text starts on the caret's cell.
  The filter is edited around its caret like every field (§6.1), and the
  list follows the text as it changes.
- Capabilities (Settings › Capabilities) are listed under their groups
  (`Core`, `Context`, `Tools`, `Search and web`), in registration order,
  each by its short name (`io`, `web fetch`) and one-line description. A
  capability states all three itself (`Capability::display_name`,
  `description`, `group`); no frontend maps an id to a name. A slot with
  alternatives is one toggle named after the slot (none has alternatives today:
  the web search choices are plugins, on Integrations).
  io's own screen holds `bash_foreground_secs` alone and, under it, a link
  row `The sandbox's settings are on Security.` that opens Settings ›
  Security on the sandbox switch (the sandbox's five settings are drawn there
  only, `settings::capability_rows::capability_page_fields`).
- Keys a server is owed (`agent::server_keys`, [plugins.md](plugins.md#where-a-person-sets-a-key)): under a plugin in `/plugins`, and on the form of a server in MCP servers (a server a plugin bundles is listed after the configured ones, by the name the model is shown and `/status` prints, `agent::settings::mcp_config::server_name`: the name MCP gave a server that is loaded, else a plugin's main server, named like its plugin, by the plugin's name (`lulu-exa`), another by `redact-paths/notes`, and the main server by `plugin/plugin` when a configured server that MCP runs has the plugin's name; the row and the form's title say the name, what the form edits and its keys stay the server's id; its form its keys), each a value row drawn with the sensitive-field widget: the value column is the note (`key set: Tavily API key`), `err` while a key the server cannot be called without is missing, the detail line the address to get it at, the editor masked and empty, `enter` saves, `esc` leaves, an empty `enter` forgets the entry. Where the keyring is off by choice (`key_store: env`) a key is read from lulu's environment (the variable of its own name, or the one `secret_env` in the user's config maps it to) and its row is a fact (`Row::fixed`: the cursor stops on it and `enter` edits nothing, no masked field): the value column is where it comes from and whether it is set (`From $BRAVE_API_KEY · set`, or, in `err` while the server cannot be called without it, `From $BRAVE_API_KEY · not set — export it before starting lulu`), the detail line the address to get it at, and the plugin's own row says `key missing: <label> (export $VAR before starting lulu)`. A **plugin's** key is read from nothing until the user allows it: its value column says `Not read until you allow it: Use $BRAVE_API_KEY` (and the plugin's own row `key missing: <label> (not read until you allow it: use $VAR)`) and an action row under it, `  Use $BRAVE_API_KEY`, writes the identity mapping to the user's own config (`enter`; the agent reloads, `/mcp` reloads from MCP servers); once allowed, the action under it is `  Stop using $BRAVE_API_KEY`. Under a plugin in `/plugins` a quiet row `asks for` names the variables its servers declare (`<plugin>/<server>: BRAVE_API_KEY (Brave API key)`), whatever the state of the keyring. `lulu keys set` refuses and names the variable to export. A plugin that owns `web_search` and declares a key has `ctrl+e` on its row in Web search, which opens its server's form on the key. The plugin's own row also says a missing key in `/status`'s words.
- MCP servers (Settings › Integrations › MCP servers) is a list of the
  servers in `~/.lulu/config.yaml` (`agent::mcp_config` owns the list and the
  form; the app's window shows the same). A server that failed to connect, or
  whose name breaks the rule of a server's name (`capabilities_core::server_name_problem`,
  which the rename form never produces), shows
  `error` in `err` and the reason on its detail line, in the words the
  capability gave it (`error: bearer token env `NAME` is not set`). An HTTP
  server's form is Name, the transport, URL, **Bearer token**, **Bearer token
  from env**, Headers, Headers from, Trusted, the two timeouts and Delete.
  Bearer token is a secret field: set, it reads `••••••••`, an edit starts empty
  and masked (`ctrl+r` shows what was typed), enter saves it as `bearer_token`
  and an empty save removes it; text with a space in it (`Bearer coco_…`) is
  refused. Bearer token from env is the NAME of an environment variable lulu
  reads when it connects (`bearer_token_env`), after the keyring entry
  `mcp:<server>:<NAME>` (`lulu keys set`), which wins when both hold one; a
  value that is not letters, digits and `_` (not starting with a digit) is
  refused with a message that points at Bearer token, and never repeats the
  text. The token wins when both
  are set; a variable that is named and not set fails the connect, the same for
  a variable named in Headers from.
- A capability's setting that takes a number checks what is saved
  (`CapabilitySetting::normalize_input`, the SDK's, so the app and ACP say the
  same). Input it refuses (no whole number, `0`, above the setting's cap)
  writes nothing and leaves the row as it was; a notice in `err` says why, the
  setting's label and the SDK's reason (`… must be between 1 and 20.`, or `… must be a whole number from 1.` for a setting with
  no cap). A switch is toggled, never typed, so no frontend meets the
  `must be true or false` reason. Empty input is not a
  refusal but a clear: the stored value is removed and the declared default
  applies again. A text setting takes anything, empty included.
- Editing a value: the field follows its label, underlined, the caret the
  terminal cursor. The edit starts with the caret after the text and is
  edited around it like every field (§6.1). The hint row
  becomes `enter save the field · esc cancel
  the edit · ctrl+u clear the field`. Secrets are masked as typed; while a
  secret field is edited the hint row ends with `ctrl+r show`, which shows what
  was typed in this edit in clear (`ctrl+r hide` masks it again). The reveal
  is part of the edit: a save, a cancel or a new edit of the same field starts
  masked, it is never remembered, and a stored secret is never read back into
  the field, so there is nothing of it to show. A field that is not a secret
  has no such key (`ctrl+r` is unbound there).
- Providers (Settings › Providers) is the list of what the Model tab picks
  from: one link row per configured provider (`providers.<name>` in
  `~/.lulu/config.yaml`), its label the name, its description `<protocol> ·
  <base URL>` (the protocol's own address in `muted` when none is set), its
  value `API key set` / `API key from $GROQ_KEY` (the variable the provider's
  `api_key_env` names, while it is set: never its value) / `no API key` /
  `keyring unavailable` or `key not used (project config)` (err), then a
  blank row and the action `Add provider`. The title scope reads `saved to
  ~/.lulu/config.yaml · API keys in the OS keyring`. The focused row's
  detail line is the Model tab's provider note (`Provider  base URL … · API
  key set · strict tool calls`). `enter` opens the provider's form (below); `ctrl+d` asks
  `⊘ Delete Groq?  enter delete · esc keep` and then removes the entry and
  its keyring entry (a keyring that refuses to give the key up keeps the
  provider; one that cannot be reached does not, and the notice says the key
  may remain there), and clears the model in use when it belonged to that
  provider (the agent is left with no model, the state of a fresh install);
  the last provider can be deleted too. The question says what the deletion
  does not undo, on the same line, in a few words: `anthropic` and `openai` keep
  resolving with no section (`⊘ Delete openai?  Still resolves: cloud default, no
  saved key.`); a provider this project's config also declares is listed again
  from there the next time the config is read, at the next start (`⊘ Delete Groq?
  Back next start: this project declares it.`, in the session the deletion also
  leaves the merged view without it); both (`Still resolves: this project
  declares it too.`). A provider only the project declares is not the user's to
  delete: `ctrl+d` (and the form's `Delete this provider`) asks nothing and says
  `<name> comes from this project's config; remove it there.` The deleted
  provider's saved effort and thinking default are removed with it, and so are the
  session's own choices for it. A fresh config lists no provider, `anthropic` and `openai` included; nothing
  re-adds a provider the user deleted. With no provider the list is `Add
  provider`, focused, and its detail line says `No providers yet. Add one to
  get started.` (the Model tab says `no providers yet: add one in the
  Providers tab`). The hint row is `↑↓
  move · ←→ section · enter open · ctrl+d delete · esc close`.
- The Model tab (Settings › Model) groups its models by the configured
  providers, a group each in name order and headed by the name as the user gave
  it (`Local Ollama`, `anthropic`), the model in use marked `in use` with its two
  links under it. A provider whose list is not in says why on one `Provider`
  row (`loading models…`, `no models`, a short line of what is wrong in `err`); `enter`
  on it, and `ctrl+e` on any of its rows, open its form with the trail `Settings
  › Providers › Groq` (the Model tab stays the highlighted tab; `esc` comes back
  to the list). A keyless local provider is asked for its models like any
  other; only a provider with no base URL (it talks to its protocol's own
  cloud) and no key is not (a keyless request there cannot succeed).
  A provider with a key it will not use, because a project config changed where the key would go
  or because the keyring's entry was entered for another address or cannot be read, says so in
  place of the generic `No API key: ctrl+e to add one.` when its list is not asked for, on its
  `Provider` row in `err`: `No API key used: a project config changed where its key goes. ctrl+e for
  details.`, `No API key used: the saved key was entered for another address. ctrl+e to enter it
  again.` (`… could not be read. …`, `… was written by a newer lulu. Update lulu first.`). The key
  fact of the provider note (the Providers tab's value and detail line, ACP's `/provider`; the words
  are `agent::present::ProviderKey`) is `key not used (project config)`, `key not used (entered for
  another address)`, `key not used (unreadable)` or `key not used (written by a newer lulu)` in place
  of `no API key`, so a keyless address a project changed is not shown as a provider that never had
  a key; in the Providers tab the value is drawn in `err`. A key that lived in the environment of a
  legacy name (`OPENAI_API_KEY`) whose protocol a project changed counts: the mark records that a
  key was there to lose. A machine with no keyring still says the keyring words first.
- The provider form (`panels/providers/form.rs`; the rules it keeps, the key and
  address ones included, are `agent::provider_ops`'s) is what `enter` on a
  provider and `Add provider` open, and what the Model tab's `ctrl+e` opens: a
  sub-screen titled with the provider's name (`Settings › Providers › Work
  OpenAI`) or `New provider`, one row each for Name (value), Protocol (link:
  `openai-compatible` / `anthropic-compatible`, a two-row picker under it),
  Base URL (value; empty is the protocol's own address), API key (value,
  masked as typed, saved to the OS keyring, never to the file; empty keeps the
  saved one), API key variable (plain text, not a secret: the NAME of the
  environment variable the key is read from, saved in the file, `not set` when
  empty, `enter` on an empty field clears it; a set variable wins over the
  keyring; a name that is not letters, digits and `_` (not starting with a
  digit), or is a variable every process needs (`PATH`, `HOME`, `SHELL`, `USER`,
  `LOGNAME`, `TMPDIR`, `PWD`, `TERM`, `LANG`, `LC_*`, `LD_*`, `DYLD_*`, ...), is refused with a message, and one read from a hand-edited file shows
  in `err` with `ignored` on its detail line; while a set variable is the key in use the
  API key row says `from $NAME`, or `overridden by $NAME` when a key is saved beside it,
  in place of `•••• set`, and never the value; a provider whose address only the project
  file sets gets no key from your own config for it, the same test the next start applies
  (the route between your file and the merged view differs): a variable typed here
  is saved and withheld in this session too, never sent to the project's, and a KEY typed
  here is refused (nothing is written: `Set the Base URL here first: this provider's address
  comes from <file>; a key is saved for the address in your own config.`; setting the Base URL
  through the form writes it to your file, and a key typed after that is saved for the
  address shown). The reload says why once (the withheld-key notice, even when the key was already
  withheld). The API key row, when a key is to be lost, stays `not set`, in `err`, and its detail line
  says `Not used in this project: <file> changes the base_url` (a keyless provider gets no
  warning); the API key variable row keeps the saved name and
  says the same), Strict tool calls
  (toggle, OpenAI protocol only) and Engine
  (link: a picker of `auto`, `generic` and the engines that serve the
  protocol, each with its usual address; one chosen with an empty base URL
  fills it; a named engine left with no base URL, as the picker leaves it for
  an engine with no usual address on the protocol, is flagged: the row is in
  `err` and its detail line says requests still go to the protocol's own
  cloud, not to the engine; `auto` and the cloud's own engine are not
  flagged), then the action `Test connection` (below). A new provider holds
  its fields until `Create provider` (a blank row above it) validates and
  writes them: a name that is valid and not taken,
  a protocol, a base URL unless the name is `anthropic` or `openai` on its own protocol
  (the two with a cloud of their own) or the engine supplies one; a key typed before it is held in memory only. An
  existing provider saves each field on `enter`, and ends in `Delete this
  provider` (`err`, a blank row above it, asked on the detail line like the
  list's). A plain `http://` base URL to a host outside the local network is
  refused with the transport check's words. Renaming one moves everything
  that names it, or none: the keyring entry (copied, read back, the old one
  removed; for a name that differs only in case too, where the keyring tells the two
  spellings apart, and where it does not the key is kept under the one entry), the
  model in use (also one chosen with `-m`), its saved effort and thinking default; a
  failure puts it all back, but a save that times out puts nothing back (the write
  may still land): it says the rename may or may not have happened and leaves
  both keyring entries. A rename is refused while this project's config sets
  anything about the provider, even a section that only restates the user's own
  values. A rename onto a name whose keyring account already holds a key that is
  not this provider's (an orphan of a provider deleted while the keyring was out of
  reach, or one written by another lulu) is refused, with that entry untouched:
  `The OS keyring already holds a key under <new> that is not this provider's.
  <old> was not renamed; remove that entry first (lulu keys forget "<new>").` The
  same when there is no key to copy: any entry under the new name is another's. An
  entry that is the very key being copied (a keyring that folds case, in a rename
  that only changes it) is no obstacle; one that cannot be looked at (the read
  fails or the backend blows up) is a refusal too. A key whose entry cannot be read is not replaced by
  the session's copy: the rename is refused (`Could not read the key of <name> from
  the OS keyring`), since the entry may hold a newer key than this session's; a
  provider marked as having a key whose keyring holds no entry still carries the
  session's key over. The effort and thinking switch this session chose for it follow
  the name too: the rename
  rides on the config reload (`AgentOp::ReloadConfig { renames }`), the agent
  moves every session's level once the rebuild succeeds, and the TUI moves its
  own copy (what the status row shows) when the agent replies that the reload
  succeeded; a reload that fails moves neither. One the TUI makes while another
  operation is pending (`Still waiting for …; the config reload follows it.`) is
  not lost: it waits, and goes out with the next reload that starts (its
  renames and message join that one's, renames of one name composing), from the
  config as it is at that moment, so the agent hears of renames in the order they
  happened. A deletion clears the session's effort and thinking switch for the
  provider on both sides once the agent has rebuilt, so a provider added or
  renamed later under that name starts at the saved default. Both sides use one
  rule: a provider the agent's previous config had and the config it is handed
  now (a reload, a model change, a saved setting) has not is gone, unless a
  rename names it and its new name is configured; the TUI keeps the provider
  names of the last config the agent took for it. So a provider removed or
  renamed by editing the YAML by hand clears its old name too; one renamed by
  hand carries no signal, so the new name starts at the saved default. Renames
  apply all at once (two names swapped swap their levels). A known residual: a
  saved setting (a new default effort, thinking, mode or profile) hands the
  agent its config with `RefreshConfig`, which has no answer, so the TUI takes
  the providers that config lost as gone when it sends it; if the agent's
  rebuild then fails, and the next one too, the agent keeps a level the TUI
  forgot.
  Whether the OS keyring (the macOS Keychain in particular) keeps two account
  names that differ only in case apart has not been checked on a real Keychain.
  The rename assumes neither answer: it writes the new account and reads it back,
  deletes the old one, reads the new one again and writes it a second time if the
  delete took it too (a keyring that holds one entry for both spellings); both
  kinds of store are tested with doubles.
  Changing the protocol resets an engine that does not serve the new one to
  `auto`. Pickers state their trail (`Settings › Providers › Groq › Engine`).
- A key is saved WITH the address it is entered for (the provider's `base_url` and
  protocol as the file will have them), and is used only there. Changing the
  Base URL, the protocol or an engine's usual address (the engine pick that fills an
  empty base URL) of a provider with a saved key moves the key with it: the form
  does it as a key write (the key row says `saving…`, `Still waiting for … nothing was
  changed.` if another operation holds the loop), rewriting the entry's address first
  and saving the change second; a failed save puts the old address back, a keyring that
  refuses changes nothing and says why. With the keyring known to be unreachable the
  change is made and the message says the saved key stays recorded for the old address.
  A key whose entry records another address (an edit of the file, another lulu process)
  is not used: one notice per start, `The saved key for Groq was entered for a different
  address, so it was not used. Enter it again in /provider.` (or `… is not in a format
  lulu can read …`; for one a newer lulu wrote, `… was written by a newer lulu … Update
  lulu, or enter the key again in /provider.`), and the key row says `not set`, in `err`,
  with the reason on its detail line (`The saved key was entered for another address, so
  it is not used; enter it again.`). A re-pointing whose save does not finish in time
  takes nothing back (the write may still land): it says the change may or may not have
  been made. Renaming copies the entry as it is, address included.
- Saving a key waits for the OS keyring (a Keychain prompt takes as long as
  the person does), so it never runs on the event loop: the write has a thread
  of its own, the API key row says `saving…` until the keyring answers, and the
  screen goes on drawing and answering keys. Meanwhile nothing else changes: the
  hint row offers only moving and `esc` (no `enter edit`; a change from elsewhere
  says `Still waiting for API key save`); `ctrl+c` stops waiting, not the write. The answer lands once, as
  the same words the form always gave: a saved key marks the provider and the
  agent reloads; a refusal or an unavailable keyring says so and changes
  nothing. `Create provider` with a typed key waits the same way, and puts the
  key's keyring entry back out if the file cannot be written; a save that does
  not finish in time keeps the entry (the write may still land) and says the
  provider may or may not have been created. Leaving the form
  while a write runs changes none of that: it ends, or is undone, whole (quitting
  mid-write or mid-undo can leave the key in the keyring with no mark on the
  provider; entering it again, or `lulu keys forget`, cleans that up).
  Renaming and deleting a provider that has a saved key are the same wait, with
  the same order as ever, each keyring step a thread of its own: a rename copies
  the entry under the new name (read back), writes the file, then takes the old
  entry out, and the form follows the new name as soon as the file has it; a
  deletion removes the entry, then the section. A file that cannot be written
  takes the copy out again, or puts the removed entry back exactly as it was, and
  the words come once the keyring is as it was; a save that does not finish in
  time takes nothing back (it may still land), for a deletion too, and says the
  outcome is unknown. A keyring that blows up after doing part of a step is
  asked again what it holds, and the step is taken back or finished from that.
  A provider with no key touches no keyring, and is renamed or deleted at once.
  Quitting mid-way can leave: after a deletion's removal answered, a provider
  still marked with no key (enter it again); after a rename's copy, a stray
  entry under the new name; between the rename's file write and the removal of
  the old entry, a stray entry under the old name (`lulu keys forget "<name>"`
  removes one; not after a rename that only changed case, where the name is the
  one entry).
- The external-edit reload (the config file changed under a running
  `lulu`) reads the files and fetches the keys on a thread of its own as well,
  holding the same slot (`Still waiting for config reload`) so no other setting
  changes meanwhile; what it read is applied when it lands, and read again when
  the wait was stopped (`ctrl+c`), the session changed or a turn started
  meanwhile. A keyring that panics under any of these (the key store is a
  third-party backend) is a refusal, and the terminal stays in raw mode: a panic
  that lulu's own catches handle (`agent::panics`: these threads, a tool, a
  capability hook) is not one the panic hook restores for, and its message goes
  to the log, not onto the screen. A second panic raised while that one unwinds
  (a destructor), which aborts the process, is restored for like any other.
  A panic a task's join handle catches (tokio's `spawn`) is not lulu's catch, and
  still restores the terminal while the TUI goes on.
- `Test connection` (an action row after `Engine`, before `Create provider`
  or the end of an existing provider's form; `panels/providers/form/connection_test.rs`; the test is
  `agent::settings::provider_ops::connection_test`)
  asks the server for its models, the request `/model` makes, and says what
  came back on its detail line. It runs as a task of its own (the screen goes
  on drawing and answering keys) and takes no pending slot: it changes
  nothing, so nothing waits for it and it waits for nothing. While it runs the
  row's value column says `testing…` (in `hint`, as `saving…` is) and a second
  `enter` is ignored. The answer is one line, in `hint`: `reachable · 12
  models` (`1 model`), or, in `err`, `401: the key was refused` (`403` the
  same; with no key sent, `401: the server wants an API key, and none was
  sent`), `could not connect: …`, `timed out after 10 s`, `the server
  answered, but not with a model list`, `the server redirected the request to
  another host or port, down to http or in a loop; not followed`, a cleartext `http://` address outside the local
  network refused with the transport check's words, `no API key: this address
  needs one` for the protocol's own cloud with none, or `HTTP 404: …` in the
  server's own words. What a server says is untrusted: it is stripped of what a
  terminal would obey (`sanitize`), put on one line, cut to 100 columns, and
  never holds the key (a server that echoes it back gets `…`); headers are never
  shown. The key goes to the address the form has and to no other. A new
  provider sends the key typed for it; with none typed, the key an existing
  provider of that name holds (a key from the environment, for `anthropic` and
  `openai`) goes only when the draft's address is the one that key was saved
  for, spelled as the project-config check compares addresses (`Config::key_for_route`).
  An existing provider has no unsaved fields (each is saved on `enter`), so it
  asks with what it has saved, and a key a project config withheld is not sent.
  A redirect is followed only to the same host and port, and never down to
  plain `http` (the one move to another port is the upgrade from `http` on 80
  to `https` on 443 of that same host; a local server that redirects
  `localhost:8080` to `localhost:9090` is not followed either): the request is
  the provider crate's, whose client refuses the rest for every request, a
  turn and a model list included, with the same words. Nothing is saved, written to the keyring or logged. The wait is
  10 s. Leaving the form, changing any field, key or choice it asked about, or
  starting another test drops the test and its answer (the request is
  cancelled); the answer comes back to no one else. A new provider with nowhere
  to ask yet (no base URL, and not `anthropic` or `openai` on their own
  protocol) says `Set a base URL first: there is no server to ask yet.` and
  starts nothing.
- A provider's API key row (Settings › Model › `ctrl+e`) on a machine with no
  OS keyring says `keyring unavailable` in `err` instead of `not set`, and its
  detail line says `No OS keyring on this machine. Set OPENAI_API_KEY in the
  environment instead.` (the variable of the provider named `anthropic` or
  `openai`, or the one the provider's `api_key_env` names; any other provider's
  line says it has no key source until it has an `api_key_env`). Where the
  keyring is off by choice (`key_store: env`; see the Security tab, below) the
  detail line says so instead of that the machine has none: `The OS keyring is
  off (key_store: env). Set OPENAI_API_KEY in the environment instead.` (the
  row still says `keyring unavailable`). Saving a typed key gives that line as
  a message and stores nothing. A run that is still on the keyring when `env` is
  chosen (the choice applies from the next start) refuses a typed key the same
  way: `key_store: env is chosen, so keys are not kept in the OS keyring (it
  applies from the next start). Set OPENAI_API_KEY in the environment instead.`
  `LULU_KEYRING=unavailable` stands in for a machine with none and says that
  (`No OS keyring on this machine`). `LULU_KEYRING=memory` sets no such state:
  the row says `not set`, and a typed key is refused by the store itself
  (`LULU_KEYRING=memory keeps keys in memory only; unset it to save a key`). The model list
  says the same in place of `No API key: ctrl+e to add one.` The row shows
  the state once it is known: from a failed read, a failed write, or a probe
  made at start when the selected model (`--model` included) cannot run
  without a key (a keyless local setup never opens the keyring). A model
  switched to later is not probed, and `/status` learns what the sheet found
  at the next reload. `/status` `api key` row says `set from $NAME` when the
  provider's `api_key_env` variable is its key (never the value), `key not used (project config)` (or `… entered for another address`, `… unreadable`,
  `… written by a newer lulu`: the words of the Providers tab and ACP's `/provider`, `present::KeyNotUsed`)
  when a key exists and is not used (whatever the variable holds; its warning says what to do), and `not set
  ($NAME is not set)` when a named variable is why there is none. Every `/status` row has
  its terminal control characters replaced by `U+FFFD` where it is built (`StatusRow::new`), the
  `cwd` and `home` paths included (replaced, not removed: a path with a character taken out could
  read as another directory). `/status` has a `keyring` row: `available`
  (not known to be otherwise), `unavailable (keys come from the environment)`,
  or, where the keyring is off by choice, `off (key_store: env; keys come from
  the environment)` (the reason is `key_store: env` or `LULU_KEYRING=memory`;
  `LULU_KEYRING=unavailable` stands in for a machine with none and says
  `unavailable`),
  and a `keyring service` row: the service the keys are kept in
  (`lulu-coding-agent:<path of the home>` for every home, the default one included,
  or `none (keys are not kept in the OS keyring)` with `LULU_KEYRING=memory` or
  `key_store: env`; `LULU_KEYRING=unavailable` still names the service), so the entries of a deleted sandbox can be found.
- A destructive action or `ctrl+d` asks on the detail line (`⊘ …?`, `enter
  delete · esc keep`).
- A sub-screen keeps the tab row and states its trail on the title row
  (`Settings  ›  Integrations  ›  MCP server github`), with `esc back`.
- The list asks for at most 12 rows and scrolls with the focused row on
  screen. A scrolled list says so: `… N above` as its first row and `… N
  more` as its last, in hint, each counting rows (not headings or blank
  rows) and taking a row of the page; the cues go before the rows when
  they would leave fewer than three. Heights follow §7.

### 9.13 Palette

A sheet (`panels/palette.rs`) opened by `ctrl+k` without a title and with
its own filter row, or by `/` at the start of the input, where it keeps the
input's keyboard and shows Commands then Skills, titled after the group it
lists first (`Commands`, or `Skills` when only skills match) like any
sheet's title, with no scope words and no heading of its own for that
group. Groups: Commands, Settings
(every settings row as `Tab › Row` with its value; the model in use's
settings and each provider's details stand for the live model list),
Skills, Recent sessions (five). Fuzzy match within each group (starts
with, holds, letters apart, then an alias, a value, or, under `ctrl+k`, a
word starting a command's description or keyword: `detail` finds
`/expand`); the typed letters bold; a command's row reads `description ·
key · alias: /x` (`Open the last step in full: output, diff, reasoning ·
ctrl+o`); a name typed whole takes the focus. `enter` runs, opens or loads;
`tab` completes a command into an empty input. It opens inside the input
box in the status row's place (§7); the moves act on it and the box stays
`hint` (§4 Focus). `esc` or a choice closes it and the status row is back.

### 9.14 File picker

A sheet titled `Files`, scoped `in ~/…` (the project), opened by `@`.
Folders end in `/` with `folder` on the right; a path's folder in muted,
the typed part bold. Keys: `↑↓ move · tab insert · enter insert and keep
typing · ctrl+c clear · esc close` (`ctrl+c` clears the input, which closes
it). Like the `/` palette, it opens inside the input box in the status
row's place, and the box stays `hint` (§4 Focus). A path's spaces, a leading `~` and
its backslashes are written escaped (`@my\ dir/a\ b.md`, `@\~$plan.docx`), as a
dropped file's are and as the loader reads them, and the fragment keeps its
escapes (the query is the name without them), so a folder with a space in its
name can be gone into; the path is coloured whole (`tag_path`). A folder's
listing shows at most 20 rows, as a query's does. `tab` on a file leaves
`@path` against the caret, still a mention, so the picker goes on listing it
until the text moves on (`enter` adds the space that ends it).

### 9.15 Detail view

The alternate screen (`tui/detail_rows.rs`, state in `app/detail_view.rs`), on the
last step, opened by `ctrl+o` or `/expand`, at once even while a turn runs;
with no step yet `/expand` says `→ No step to open yet` instead. Title
row: the step row (a thought or a draft with `▾`) and `step 3 of 7` on the
right; a rule; the whole content (a diff, a run's command then its output,
a read's excerpt, a search's hit lines or a map's rows, a thought or a draft as markdown; a step that still runs is
a step too, and a running command shows the lines it has printed so far
(`ToolProgress`, put on the step by the reducer), `No output yet` before the
first and `More output when the command ends` once the tool's budget for what
it shows is spent, until its result replaces them; a `wait` or a `stop` opens on
`$ <the command of its job>` too, and a `wait` streams the job's lines the same
way (the terminal draws no link to the `bash` step that started the job, and no
tag on it: the app does); one stopped, denied or
timed out keeps them under `What it printed before it ended:`); a rule; the hint row
`↑↓ scroll · ←→ previous or next step · / search · y copy · esc back to the
conversation`; the status row, bare, without the input's box (§9.3). `/` opens a search field on the lower rule
(`/ query`, `2 of 5`; matches on `accent_soft`, the current bold), edited
around its caret like every field (§6.1): a change to the query seeks again,
a caret move alone keeps the occurrence the view is on; `y`
copies the content as plain text and says so there. Nothing prints and no
reflow runs while it is open; an approval closes it so the card is seen.

### 9.16 Welcome

Printed once at start into scrollback (`runtime/welcome.rs`), a blank row
before and after it, for the width of the terminal as it is printed; a
reflow prints it again for the new width. No border (a box in scrollback
breaks when the terminal narrows and its rows re-wrap) and no recent
sessions (they are in `/resume` and `ctrl+k`).

```
    ▀▄▄▄▀            lulu  0.1.0  ·  coding agent for local LLMs
  ▄▄█ █ █▄▄          ~/Development/lulu-coding-agent
    ▀███▀            main  ·  Rust  ·  CLAUDE.md
    ▀   ▀ ▀▀ ▀▀ ▀
```

The picture shows the `NO_COLOR` form (with colour a solid cell is a space
on `accent`). From 60 columns the status row under the input already shows
the mode, the provider and model and the reasoning in brief (§9.3), so the
welcome does not repeat them; it has no labels. Narrower, the status row
keeps what §7 says, and the rest is in `/status` and `/model`.

The logo is a pixel neuron: a soma with two eyes, six limbs and an axon that
runs right along the bottom row and fades. It is one grid of 15 × 7 pixels,
the same at every width. Drawn in half blocks it is 15 columns by 4 rows in
the gutter, and one pixel is one column by half a row: a cell holds two pixels, the upper and the
lower of a pair of pixel rows (the last row, odd, pairs with an empty one).
A cell whose two pixels are of one kind is a space with that kind's token as
its background, which fills the whole cell in every terminal; a cell with
only the upper pixel is `▀` and one with only the lower `▄`, in the colour of
the pixel's kind as a foreground; a cell with neither is a plain space. The
body (the soma, the limbs and the axon's first bead) is `accent`, the axon's
middle bead (two pixels wide) `axon_mid` and its far bead `axon_far` (§4). A
cell holding two kinds is `▀` in the upper's colour on the lower's. Under
`NO_COLOR`, where no background shows, a solid cell is `█` (as the picture
shows it) and every glyph is in `text`, so the axon's fade is not shown.

Solid cells are painted backgrounds, so the body joins in every terminal.
macOS Terminal.app draws block characters from the font, shorter than its
rows, so a `▀` there leaves a gap above it. There the neuron's sixth pixel row
is `..#####........` instead of `...###.........`, so the body's lower
corners are whole cells and the body is squarer; no cell holds two kinds, and
the only `▀` under a filled pixel are the two feet, where a hairline separates
each from the body. Under `NO_COLOR` a `█` has the gap too. It is Terminal.app
when `TERM_PROGRAM` is `Apple_Terminal`; inside tmux or over ssh that variable
is not Terminal.app's, so the ordinary neuron is drawn. The goldens and the
README pictures draw the ordinary neuron.

The details start four blank columns after the neuron, top-aligned with it,
in column 21 at every width that has the neuron. They are three rows beside its first three; its rows
below the third stand alone, the axon last. The rows fit the room they have
after the neuron; no width tier changes them.

- **Who**: `lulu` (accent bold), the version and, only when the whole row
  fits in the room, `coding agent for local LLMs` (hint); the tagline is
  never cut, so a narrower row is `lulu  0.1.0` alone.
- **The folder**: the project in muted, shortened from the left behind `…/`
  to the width of the row, never past its own name. In a defined project's
  primary (or a worktree of it, [projects.md](projects.md)) the project's
  name leads it, in text, then ` · ` in hint and the path (`lulu ·
  ~/Development/lulu-coding-agent`; the path still gives way first, and the
  name takes at most half the row, cut with `…`); a folder no `projects:`
  entry finds shows the path alone.
- **The facts**: the branch in text, then the languages and the profile's
  guide file in hint (`claude/x  ·  Rust, Json  ·  AGENTS.md`), joined by
  `  ·  ` in hint; the guide is the primary's file name when it has the
  only one, else a count of the root guides (`2 guides`, a project's sources
  counted with `guides: all`). The branch is the one the
  workspace-context capability reads for every request, in a linked worktree
  too (its `.git` is a file naming its own git folder). A part there is none
  of is left out with its separator, and with none of the three the row is
  left out.
- **Too narrow**: when the details would have fewer than 16 columns beside
  the neuron (a terminal under 39 columns), the neuron is left out and the
  details start at the gutter.
- A row too long is cut with `…` two columns before the edge.

**`lulu --worktree`** starts the session in a git worktree of its own
(`agent::worktree`, the same functions as the app's New session in a
worktree, `app.md` §7): before anything reads the working directory `lulu`
makes `<folder>/.lulu/worktrees/<name>` on a new branch `lulu/<name>` from
`HEAD` and moves into it, so the session's tools, shell, project config and
saved `cwd` are the worktree's and the welcome's project and branch are its
own (`lulu: worktree lulu/ab12cd34 at <path>` is printed first, on stderr).
`/title` renames the branch to `lulu/<title-slug>` while it has no commit of its
own and is not pushed. Outside a repository, without git or with no commit it
prints the SDK's words and exits with status 2, before any model call. It
cannot be combined with `--session` (a saved session runs where it was saved)
or a subcommand. The worktree stays when `lulu` exits, unless nothing was saved
in it: a clean one is then removed with its branch, and one with a file the
person made is kept and said (`lulu: 1 worktree with uncommitted files
kept`). `/resume` delete (and the picker's `d`) takes the deleted session's
worktree with it by the same rule as the app (`agent::sessions::worktree::plan`): a clean
one goes unasked, the branch kept; this terminal's own folder, or another saved
session in it, keeps it and says so; with files not committed the question card
asks (`Delete the worktree of 3fa2c1?` over `Uncommitted: a.rs. Remove deletes
them; the branch is kept.`, `enter` deletes, `esc` keeps). `/archive` keeps it:
the agent stays in it.

**`lulu --session <id>`** opens a saved session in the folder it was saved in,
whatever folder `lulu` is started from (`agent::sessions::session_folder::start`,
[sessions.md](sessions.md#a-saved-session-runs-where-it-was-saved)): before
anything reads the working directory `lulu` moves there, as `--worktree` moves
into its worktree, so the tools, shell, sandbox, project and its config, guide
files and the welcome's folder are the session's own (a worktree's, for a
session saved in one). Started elsewhere, a notice says so (`Session <id> runs
in <folder>, the folder it was saved in.`). A folder that is gone prints the
SDK's words (`lulu: Session <id> was saved in <folder>, which is not there any
more; …`) and exits with status 2, before any model call; a session that
recorded no folder runs where `lulu` started, with a notice (`Session <id> has
no saved folder; it runs here, in <folder>.`).

### 9.17 Aside

`/aside <question>`: a side question, answered once without touching the
conversation (`tui/aside_card.rs`, state in `app/aside_run.rs`). It is for "what does
this flag do?" while a turn runs. The card is live-area only: it is never
printed into scrollback, so it leaves nothing behind when it closes.

```
  ╭ Aside ───────────────────────────────────────────── not saved ╮
  │ what does --no-verify do?                                     │
  │                                                               │
  │ It skips the pre-commit and commit-msg hooks, so a commit     │
  │ goes through even when a check would have failed.             │
  ╰───────────────────────────────────────────────────────────────╯
  esc dismiss
```

- **Place**: between the question card and the queue (§7), in the content
  column, with the keys row under it and a blank row between it and the
  input. It owns no blank above it: the live line's tail separator, a
  question's trailing blank or scrollback's own supplies it, and
  `Section::AsideSep` adds one only when none does.
- **Border and focus**: `line`. The input keeps the keyboard, so you can go
  on typing or queue a message with the card open (§4 Focus); accent never
  borders a box.
- **Title**: `Aside` (`present::ASIDE`) bold on the left, `not saved` in `hint` on the right,
  so the card says what it is not.
- **Body**: the question as you typed it, in `muted` with its chips and tags
  in their colours (§9.1; the side agent is asked the text a chip stands
  for), one line, then a blank row, then
  `⠋ Thinking` (`accent` spinner, `muted` word), or the answer as assistant
  prose (§9.8, markdown, in the terminal's own foreground), or
  `✗ <reason>` for a failure. An answer is cut at 10 rows with `…`. The
  question and the answer are sanitised like any model text.
- **Keys**: `enter keep · esc dismiss`. `esc` is rung 4 of the esc ladder
  (§6.2): it closes before the turn stops, so one `esc` never cancels a turn
  by accident; an approval or a confirmation answers `esc` first. `enter`,
  on an empty input once the answer is in, prints the card into the
  terminal, a `→ Aside · <question>` notice (§9.9) and the answer as
  assistant text (§9.8), and closes it; the transcript is still untouched.
  It comes before `enter resume` or `enter try again` (§9.10) while the card
  is open. With text typed, `enter` sends the text as ever. The card's keys
  row comes from the keymap of the moment, never by hand (§6.3): with a
  sheet, a list or a question over the card it names the step `esc` takes
  first (`esc close`, `esc deny`). While the card is open the live line
  drops `esc stop`, and the card's keys row is the one place `esc dismiss` shows
  (the status row's slot offers `ctrl+o expand` while there is a step to
  open, and `? keys` on an empty input otherwise, §9.3). With the shell card
  up `esc` is its (rung 4 of the ladder, §6.2): its keys row says `esc skip`
  and the aside card's does not say `esc` again.
- **One at a time**: a new `/aside` replaces the card; an answer to a card
  that is gone is dropped. `/clear` and `/resume` close it: it was about the
  conversation that is gone.
- **Short screens**: the card gives up its answer's rows after the hint row,
  the blank rows and the box's rule and before the live line and the input (§7), and keeps
  its borders, its keys row and its question.
- **A side agent, not the session's**: the answer comes from a second,
  tool-less agent built for the one question (`agent::aside` in
  `sdk/agent`, on the SDK's stateless path; `cli/src/slash/aside_command/side_agent.rs` hands it
  the sanitizer): the same provider and model as the session's, its
  own one-paragraph prompt in place of the agent's tool instructions, and
  the sanitizer on the answer. It runs the request cycle like a turn (the
  context budget and its floor, redaction, the model's settings) over the
  settled turns saved under the session, so the turn still running is not
  in what it reads, and it records nothing. It never enters the session
  agent's op queue, so it can hold up neither an approval nor a stop.
  An editor asks it over ACP too, with the same words (`acp.md` §9.17).

### 9.18 Shell card

`!cmd` runs your own shell command (`events/submit.rs`) in the session's
folder, where its `bash` starts (`agent::commands::shell::run` takes it, so a frontend
with several sessions never runs it in the folder its process happens to have
been started in). The run is its own process group, killed whole at the
2-minute timeout: what the shell started (`sleep 30; echo done`, a dev server)
goes with it, as with the `bash` tool. `esc` stops a run still going
(rung 5 of the esc ladder, §6.2): the run is dropped, which kills the shell
and what it started, and it ends as the stopped step (`agent::commands::shell::stopped`:
`Run` and the command, `└ Stopped before it finished`, the words a stopped
turn's step has). The stop is `agent::commands::shell::Runs::stop`, the same in the app
and in the editor's `session/cancel`; a stopped run is printed like any run
(during a turn, after the turn's rows) but asks nothing, since it kept no
output: no card, nothing to save or skip, never sent with a message. A card
asking about earlier runs closes first (`esc` skips them), then the command
stops. Each run that ends by itself
ends with a choice, made with its output in front of you: `enter` saves it into the
conversation, `esc` skips it. Save is the default (`app/mod.rs`,
`tui/shell_card.rs`).

```
  ╭ Shell ─────────────────────────────── goes with your next message ╮
  │ ✗ cargo test -p lulu status  31 lines                              │
  │                                                                    │
  │ … 22 more lines                                                    │
  │ test result: FAILED. 29 passed; 1 failed                           │
  ╰────────────────────────────────────────────────────────────────────╯
  enter save  ·  esc skip
```

- **When it ends**: between turns its step row (§9.6) is printed at once.
  During a turn it waits in the card, never printed between the agent's own
  steps, and the card shows the last 10 rows of its output (`OUTPUT_ROWS`),
  after `… N more lines` when there are more.
- **Card**: like the aside card (§9.17): in the content column above it, a
  `line` border (the input keeps the keyboard), `Shell` bold on the left and
  `goes with your next message` in `hint` on the right, then a row per run
  asking: its glyph, the command in `muted`, its size in `hint`. Its keys
  row comes from the keymap of the moment (§6.3). Short of rows the output
  gives up its rows from the top; the runs' rows stay.
- **Keys**: `enter save` on an empty input; `esc skip` (one verb, like every
  key in a hint row; what is skipped is the saving, the output is already on
  screen), rung 4 of the
  esc ladder (§6.2), before the aside card and before the turn stops.
  Sending a message, or queueing one during a turn, with the card up saves
  it: the common flow, `!cargo test` then "fix it", costs no key, and
  leaving output out is always a deliberate `esc`.
- **Saved**: a run that waited out a turn is printed when the turn ends,
  after the turn's rows. Every saved run goes with the next message sent,
  in the order they ran, as a text part of its own after the message's
  words: the command, whether it succeeded, and its output, cut to the
  window's tool-output budget (`spill::offload_budget`), head and tail kept,
  the cut named. Nothing is appended to the conversation by itself, and
  `@` mentions in the output are never expanded. A run that ended during a
  turn is marked as such, since it may show files as they were then. The
  message bar shows only the words typed, and input history recalls only
  them. `/retry` keeps the runs, with the question they went with.
- **Skipped**: a printed run gets a notice (§9.9), `!cmd skipped, not saved
  into the conversation`; one that waited out a turn leaves nothing behind.
- **A conversation left**: `/clear`, `/archive` and `/resume` drop the runs
  asking or saved, with the conversation they belonged to, and kill a run
  still going; a run that ended just before, its end not yet shown, is dropped
  too and never lands in the new conversation. Quitting does the same.
- **Not shed**: saved output is part of a user message, so the shedding of
  old tool output does not reach it; the budget cut is its bound.
- **TUI only**: ACP editors run commands in their own terminal, and
  one-shot has no `!`.

## 10. Commands

Canonical names, with aliases. The table is one enum in
`sdk/agent` (`agent::commands::Builtin`: name, description, usage,
aliases, keywords, scope, and whether it waits for the turn).
`slash/catalog.rs` maps each to its handler; the keys sheet and the
palette read it there. A command is a place or an action, never a provider: web
search has one command and one section, its plugins listed from the registry's claims (`slash/tests/verbs.rs` fails on a
command naming one). An entry may name the key that does the same
(`shortcut`, the keymap's binding) and its scope: a terminal-only one
(`CommandScope::Tui`) is left out of what ACP advertises by that marker.

| Command | Opens or does |
|---|---|
| `/model [provider:id]` | Settings › Model; with an argument, sets it (notice). A provider's details (`ctrl+e`) end with `Engine`: a picker of `auto` and each engine, saved to the provider section of the Lulu home's `config.yaml`; naming one fills an empty base URL with its usual address. The model in use has `Model settings` (each field saves to the user's own `config.yaml` as you leave it; the limits are `Context window`, `Reply room` and `Thinking budget`, the app's names; a value lulu would ignore, such as `0` or an implausible window, is refused with `agent::present::setting_refused`'s words, a saved limit says `limit_saved`'s, and a field the project's config sets to another value says `setting_overridden`'s, the project's value staying in force) and `Engine and limits` (read-only: the engine and how it was known, the window, input limit and output cap each with its source, the input budget, what each part of a request may take (`Reply room`, `Thinking allowance`, `Tool result cap`), and the engine's own setting for a window it reports, in `agent::present::model_fact_rows`'s words; where the engine names the model's training maximum it has a `Training maximum` row of its own (`N tokens, named by the engine`) before that setting, which is left out once the window is at or above the maximum; the sheet's title follows the model in use through a config reload) |
| `/provider` (`/providers`) | Settings › Providers: the configured providers as links (name, protocol · base URL, whether it has a key), `Add provider`, and `ctrl+d` to delete one (§9.12). In ACP a read-only table |
| `/mode [manual|auto|bypass]` | Settings › Permissions; alias `/permissions` |
| `/effort [level]` | Settings › Effort: the reasoning effort level, the provider's own levels (no `off`) |
| `/thinking [on\|off]` | Settings › Effort: thinking on or off, apart from the effort level, which is kept while it is off and applies again when it is on. Only where the engine has an independent switch (its `EngineProfile`): elsewhere the sheet's Thinking row is locked and the command says so (`present::THINKING_UNSUPPORTED`) instead of mapping `on` or `off` onto an effort level |
| `/profile [name]` | Settings › Profile |
| `/project [add <path> \| remove <path> \| new <name>]` | The project of the folder lulu started in, in `agent::commands::project::command`'s words (the app's `/project` opens its dialog instead and says so when typed with words, [app.md](app.md) §9.20; ACP does not list it, `CommandScope::TuiAndApp`). Alone it shows the project: its name, its folders (the first is the primary, `~` for the home) and, for a folder no project has, that it is its folder alone. `add <path>` and `remove <path>` change the folders and `new <name>` names the project (a folder with no record gets one), each saved to the user's own `config.yaml` through `commands::project::set` (never a project file's) with the SDK's refusals (`The project is not saved: …`: a folder twice, the primary as a source, a folder inside another or containing one, a path that is not absolute or not a folder, `remove` of a folder the project does not have or of its primary); in a worktree the project is the owning primary's. A save says `Saved project "lulu". Restart lulu to use its folders.` (`present::project_saved_restart`): the running session's folders were fixed when it started, and `/project` alone says `In effect in this session:` beside the saved ones while the two differ (`present::project_report`). At start a project name another command already has is noticed once (`agent::commands::project::hidden_command_notice`, in the app too) |
| `/settings` | Settings, on the tab last shown (Model at first) |
| `/capabilities` | Settings › Capabilities |
| `/sandbox [on \| off \| network on\|off \| secrets on\|off \| processes on\|off]` | Bare, Settings › Security on the sandbox switch ([sandbox.md](sandbox.md)); in ACP, the page as a report and the usage. A form waits for a turn in flight, then sets one, saved as the default each session's next turn runs under, in `agent::commands::sandbox`'s words (`Sandbox network off. Applies from each session's next turn.`, or `Sandbox network off. Applies when Sandbox is on.` while the switch is off); on Windows every form, bare included, says `The sandbox is unavailable on Windows: commands run without it.` |
| `/security [keys keyring\|env]` | Settings › Security; `keys keyring` or `keys env` saves where provider keys are kept in the user's own config and says it applies at the next start, the sheet not opened (`Usage: /security [keys keyring\|env]`, `agent::commands::security::USAGE`). The tab is `agent::commands::security::page` drawn as a sheet: **Sandbox** (io's five sandbox settings as toggle and value rows, each with its description on the detail line, under a note saying whether the sandbox is in force and by what; when it is on but refuses every command, the note says so in a few words and a first fact row, `Commands cannot run`, gives the reason with the fix on its detail line; while `sandbox` is off the four under the switch are dormant in the page's model (`Row::dormant`), so they are drawn dimmed (label `muted`, value `hint`), `enter` on one opens no field and changes nothing but answers `Turn Sandbox on first.` (`SheetEvent::Dormant`), and an inert row `Applies when Sandbox is on.` closes the group; the saved values are kept and are as saved when Sandbox is on again), **Permission mode** (the three modes, `enter` saves the choice as the Permissions tab does), **Guards** (what each guard reads and does in the mode in force, from the permission capability's own policy), **Protected places** (lulu's own folders, under a note that says what the mode in force does with a delete and a write there: both ask in Manual and Auto, and Bypass refuses a delete and runs a write) and **Keys** (two choice rows, `OS keyring` and `Environment`, the saved one chosen, `enter` saves it as `key_store` in the user's own config with a message that it applies at the next start and no reload of the agent; then an `In force now` fact only while this run differs from the saved choice, which is a change not yet started or `LULU_KEYRING`, which wins; then the keyring and its service as facts, `off (key_store: env; …)` where the keyring is off by choice); the sheet's note says sandbox changes apply from the next command and where keys are kept from the next start; a group's note is a row the cursor skips (`Row::inert`), while a fact (a guard, a protected place, the keyring) is a row the cursor stops on and `enter` does nothing with (`Row::fixed`, as on `/skills`' folders), because the list scrolls to the focused row and a skipped fact would keep the Keys' choices below it off the screen; the filter lists notes and facts alike (`Sheet::shown`), and only the command palette's list of every setting (`every_row`) leaves out the notes. In ACP the page is Markdown tables |
| `/mcp` | Settings › Integrations, that row's sheet |
| `/websearch [name]` | Settings › Integrations, the Web search section on the one in use: every installed plugin that declares a `web_search` alias, its value column saying where its claim stands (`plugin`, `plugin · off`, `plugin · shadowed by <plugin>`, `plugin · asks before it loads`). `enter` chooses one: the plugin is turned on and the other claimants off. `ctrl+e` opens the keys a plugin's server is owed (its key rows, as in Settings › Integrations › MCP servers › <plugin>/<server>). With no search plugin installed the section is one row, `Search plugins`, `none installed`, focused, and its detail line says `Lulu has no web search of its own. Add a plugin with `lulu plugin add lulu-tavily` (or lulu-brave, lulu-exa).` While the config switches web search off here (a project's `tools: { web_search: { enabled: false } }`), nothing is chosen and that row's detail says `The config switches web search off here, so no plugin serves it.` instead (`agent::settings::capability_rows::web_search_notice`), and `/websearch <name>` says that as a failure. With a name (`/websearch lulu-tavily`), chooses it and reloads (`Web search uses lulu-tavily from the next turn.`), in `agent::settings::capability_rows::web_search_ask`'s words, as ACP and the app do |
| `/logger`, `/telemetry` | Settings › Logs |
| `/resume [id \| --archived]` | Sessions sheet (`enter` load, `ctrl+d` delete), the pinned sessions first, in the order they were pinned and however old, each row marked `pinned`, then the newest; archived sessions left out (`--archived` lists those alone, see `/archive`; an archived session is never pinned). The terminal shows the pins but has no pin command: sessions are pinned in the desktop app (the sidebar's row menu and the palette). Aliases `/session`, `/sessions`. A session saved in another folder (a worktree of this one included) is not loaded: the agent works in the folder `lulu` started in, and the error says where the session runs and how to open it there (`Session <id> was saved in <folder> and runs there, not in <here>. Open it with lulu --session <id>.`, `agent::sessions::session_folder::load_here`); one that recorded no folder loads here, with a notice (`Session <id> has no saved folder; it runs here, in <here>.`). Until the load lands the status row shows the loading session's mode, effort and profile, and a message sent is queued (`↳`) and sent under it. A load that fails sends none: their text goes back in an empty input, each image under its chip, with an error; when the input holds text they stay in its history (`↑`) with their images, which `↑` brings back under their chips. A session being loaded is not deleted from the sheet (`ctrl+d` says it is being loaded), as the active one is not deleted mid-turn. `/clear` drops them, as it drops messages queued behind a turn. A loaded session leaves the notice `Session loaded: <id>.` and prints its last 10 turns under it, folded (§9.4, Resume); the reducer holds the session loaded and none of the one left, so `/copy`, `/copy N` and `ctrl+o` read the loaded turns ([sessions.md](sessions.md)); `lulu --session <id>` does the same at startup |
| `/archive` | Puts this session away and starts a new one, as `/clear` does: the screen is cleared and the agent reset, and the session is kept, marked archived, and left out of the sessions sheet, the palette and every frontend's list. The words are `agent::sessions::archive_current`'s (`Archived <title>. Started a new conversation.`; while its turn runs or waits, `Session <id> is in use; finish or cancel the turn first.`; before anything is saved, `Nothing is saved yet to archive; send a message first, then archive the session.`) ([sessions.md](sessions.md)). `/resume --archived` opens the sheet (titled `Archived sessions`) on the archived sessions alone, each row marked `archived`; loading one restores it (`Restored <title>`), as `lulu --session <id>` does at startup |
| `/title <words>` | Names this session: the sessions sheet (`/resume`) and every frontend's session list show the name instead of the first message ([sessions.md](sessions.md)). The words and the notice are `agent::sessions::title::set`'s (`Session titled: <name>`; `Usage: /title <words>, or /title --clear for the first message` with none, and `/title --clear` takes the name back (`Session title cleared; it is called its first message again.`); before anything is saved, `Nothing is saved yet to title; send a message first, then name the session.`) |
| `/skills [text]` | Skills sheet: every skill a switch, on or off (a global one too, none locked; an off skill is in no index, no `/name` and no `use_skill`), its trust and folder on the detail line (`Asks before it loads · .lulu/skills`, `Always trusted · ~/.claude/skills · managed by Claude Code`), `ctrl+d` removing a skill in lulu's own folder after its question, then Folders (each folder the session lists, lulu's `~/.lulu/skills` and `.lulu/skills` first, then every convention's, then the ones the user added) and Reload. A convention's folder, or one the user added, is a toggle: `enter` turns it on or off and rereads the skills, its words (`2 skills`, `1 skill`, `none`, `missing`) after its name while it is on and `off` by its switch while it is off; lulu's own and a plugin's are quiet facts with their words on the right, and none of the three is deleted. `ctrl+d` on a folder the user added asks `Stop reading skills from <label>? The folder stays on disk.` and then forgets it (the folder is untouched), saying `No longer reading skills from <label>; the folder itself is untouched.`. The detail line under a folder row says how one is added, `Add a folder with /skills folder add <path>`: the sheet has no field to type it in. The sheet scrolls, so Reload is below the folders: arrow down to it, or `/skills reload`; `text` fills its filter, so `/skills reload` lands on Reload. The forms `new <name> [--project]` (lulu's global folder, or the workspace's `.lulu/skills`, trusted to the content it wrote), `remove <name>` (asks first; lulu never removes another agent's skill), `trust`, `untrust`, `on` and `off <name>`, and `folder add`, `remove`, `on` and `off <path>` (the folders skills are read from: every convention's is listed under every profile, and the user adds their own) act without the sheet, in the skills capability's words (`capability_skills::ops`), as ACP does |
| `/plugins [text \| reload \| on \| off \| trust \| untrust \| remove <name>]` | The Plugins sheet ([plugins.md](plugins.md)): every plugin a switch, on or off, under Project and Global, with its description and, on the detail line while it has the focus, its state in the skills sheet's words and its folder (`Trusted: loads without asking · .lulu/plugins`, `Asks before it loads · .lulu/plugins`, `Off · .lulu/plugins`); a project plugin that asks has a `Trust` row under it; beneath each plugin one quiet line per hook it declares (`before_tool  bash\|write · 500 ms · passed in 4 ms`, `after_turn  async · not checked`; a failed check reads `failed: Protocol(IdMismatch) · …` in `err`), each entry the loader refused in `err` with what it does (`denies every call in its phase`, `skipped`), and `includes  1 skill · loads once trusted` (what would load its parts, said once: `loads when switched on` for a plugin that is off, `not loaded` where no switch of the plugin's would load them, as with the plugins capability off; a part alone is marked when the agent reads the others, `2 skills · 1 server (not loaded)`), then one `runs` line per server it bundles, read-only (`runs  chrome · npx -y chrome-devtools-mcp@1.12.0 --user-data-dir=${PLUGIN_DATA}/profile … · through lulu's egress proxy`), and one `note` line for each thing the loader found about its skills and servers (`note  type invalid: MCP is off: …`, in `err` for a rejected or invalid part). `enter` flips a plugin or runs Trust, `ctrl+d` removes a plugin's folder after its question (its data stays), and the last row is Reload. `text` fills the filter, and a hook line is found by its plugin's name. The rows are `capability_plugins::sheet::entries`, drawn by no mapping of the terminal's own. The forms `on` and `off <name>`, `trust` and `untrust <name>`, `remove <name>` (asks first) and `reload` act without the sheet in the capability's words (`capability_plugins::ops`), each ending with the skills' `Reloaded skills: N added, N removed.` |
| `/context`, `/status` | Read-only sheets; `/status` has a `Limits` group, the same facts as `/model`'s `Engine and limits`, then what each part of a request may take, before the engine's own window setting (`Reply room`, `Thinking allowance`, `Tool result cap`: `present::plan_rows`); `/context` shows the same three rows in a `Plan` group under its window rows. One-shot `lulu -1 /status` prints the same report as Markdown |
| `/aside <question>` | A side question on a card (§9.17); not saved |
| `/keys` | Keys sheet, by context, then every command and skill; `?` on an empty input is its key; alias `/help` |
| `/expand` | The detail view on the last step (§9.15), as `ctrl+o`; runs at once, even mid-turn. Terminal only: ACP never advertises it |
| `/clear`, `/compact`, `/copy [n]`, `/retry`, `/exit` (`/quit`) | Act, then a notice (`/copy 2` copies the response before the last, over the turns that have an answer; `commands::plan::copy`) |

The Effort tab holds two groups (golden `screens/effort.txt`): **Thinking**,
`on` and `off`, one chosen, only where the engine has an independent switch
(a locked row, `this engine has no independent switch`, otherwise), and
**Effort**, the levels lulu can back for the model (`agent::effort_levels_for`: the model's own where its list published them, else the ones the person declared under the provider as `effort_levels`), kept while thinking is off; where it can back none a locked row stands in place of the levels (`agent::EffortUnavailable::row`): `this engine or model takes no effort hint, so lulu sends none` for an engine that ignores the hint (its profile records it: oMLX, `mlx_lm`) or a model whose list says it has no effort control, `unknown for this model: set effort_levels under the provider` where it cannot tell. `/effort <level>` says the same (`present::EFFORT_IGNORED`, `present::EFFORT_UNKNOWN`) and sends nothing. `enter`
uses the focused row and saves it as the default, for either group;
`/thinking` opens it on the Thinking row, `/effort` on the level. The note
under the list says what each is. The status row shows the reasoning in brief (`On`, `Off`, `Low`, §9.3);
the long words (`Thinking: on · Effort: low`) are `/status`'s reasoning row.

Settings tabs: Model · Providers · Permissions · Security · Effort · Profile ·
Capabilities · Integrations · Logs; `←→` switch them from any level but a field or a
confirmation. The aliases work in every frontend: an editor
runs `/permissions` and `/session` as `/mode` and
`/resume` (`acp.md` §10). A value `/mode`, `/effort` or `/profile` does not
know (`/thinking` among them) is an error in `present::unknown_setting`'s
words, the same in ACP:
the value and the choices.

## 11. Screens

The golden screens (`panels/render_tests/screens_tests.rs`, goldens in
`panels/render_tests/screens/`): each drawn whole, as the terminal shows it,
at 120 × 32 (the narrow one at 80 × 24; `model`, `settings` and `form` at
120 × 40, since their gaps of half a row are whole rows in a terminal), in dark
and light, 24-bit and
256-colour, and `NO_COLOR`. The text must equal its golden (under `NO_COLOR`
a solid cell's `█` reads as the blank it is with colour); the colours
must be the theme's tokens and give every cell the same role in dark and
light. `just screenshots` draws the README's tour and stills through the
same compositor.

Every screen holds the input box with its status row, or with the open
sheet, palette or file picker in that row's place, and nothing under it;
the detail view draws the status row bare. On each of them, and on states they do not draw, no key of
the keymap is drawn twice by the chrome (a test walks them, its phrases
taken from the keymap). Two things are drawn twice by design and left out: a
diff's fold row `… N more lines  ctrl+o expand` (content, which opens that
diff where it stands) and a sheet's way out (`esc close`, `esc back`, on its
title row and its keys row, §9.12).

| Screen | Shows |
|---|---|
| `welcome` | The first screen |
| `welcome-project` | The same in a defined project's primary: the project's name leads the folder row |
| `working` | A turn in progress: steps with reads folded, a diff, a run, the live line, the next message typed |
| `done` | A finished turn: the answer, its footer, a follow-up |
| `diffs` | Word emphasis, a hunk header, a new file folded |
| `approval` | A question card |
| `aside` | An aside card answered above the input while a turn runs |
| `palette` | The palette over `/mo` |
| `model` | Settings › Model, providers as groups, the model in use's two links |
| `model-no-key` | The same tab with a provider whose key is not used (a project config moved its address): the reason in `err` on its row, `key not used (project config)` on the detail line |
| `providers` | Settings › Providers: three providers, one with no key, `Add provider`, the detail line |
| `provider-new` | A new provider's form, the API key being typed (masked, the caret shown) |
| `provider-edit` | An existing provider's form, with `Delete this provider` |
| `provider-saving` | The same form while its API key is written to the OS keyring: the key row says `saving…` |
| `provider-testing` | The same form while `Test connection` waits: the row says `testing…` |
| `provider-reachable` | The same form after a test the server answered: `reachable · 12 models` on the detail line |
| `provider-unreachable` | The same form after a test that failed: the answer in `err` on the detail line |
| `provider-engine` | The engine picker over a provider, each engine with its usual address |
| `provider-engine-unset` | A provider's form with an engine named and no base URL: the Engine row flagged |
| `skills` | `/skills` at its Folders: lulu's own folders as facts, the profile's convention folders and another convention's (`off`) as toggles, a global folder and a project folder the user added, a plugin's, the focus on a folder the user added with `Add a folder with /skills folder add <path>` on the detail line, the rows above and below counted in the cues |
| `security` | Settings › Security: the tab row, the sandbox's note and switches on the first, dimmed under the switch that is off, with `Applies when Sandbox is on.` closing the group, and a cue for the 16 rows below (drawn with the sandbox switched off, so its words do not depend on the kernel) |
| `security-keys` | The same tab on the full-size terminal, the cursor on the Keys' `Environment` choice (saved, the OS keyring still in force): the list has scrolled past the guards and the protected places to the Keys' note, both choices and the `In force now` fact, with the rows above and below counted in the cues |
| `settings` | Settings › Capabilities: tabs, the filter's rule, groups, toggles, locked rows, a scrolled list with its cues |
| `form` | An MCP server's form, a field being edited, a scrolled list with its cue |
| `files` | The `@` file picker |
| `detail` | The `ctrl+o` detail view |
| `states` | Problem states, notices, a delete confirmation, bypass |
| `narrow` | 80 × 24 |
| `limits-detected` | Model › Engine and limits: an engine that reported its window, its own setting for it |
| `limits-below-training` | The same with a window below the training maximum the engine names: its own `Training maximum` row beside the setting |
| `limits-configured` | The same with an engine named in config and a configured window and cap |
| `limits-unknown` | The same before anything is known |

To update them after an intended change, run `cargo test -p lulu
--all-features -- --ignored bless_the_golden_screens` and read the diff.
