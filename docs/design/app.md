# The app design ("calm desktop")

Status: implemented. The app is epic #449 (milestone "Lulu app"): sixteen
tickets, fifteen pull requests of code and this one of docs. Where the build
departs from the first design, the section that describes it says how and why.

| Ticket | PR | What it built | Sections |
|---|---|---|---|
| #451 | #468 | `clients/app` on gpui-kit, the bridge, the theme, one window, the `-p` gates | §4, §7 |
| #452 | #467 | one turn reducer in the SDK for every frontend | [frontends.md](frontends.md) |
| #453 | #466 | registration, provider, model and key operations and the slash decisions moved from `clients/cli` into `sdk/agent` | [architecture.md](architecture.md) |
| #454 | #471 | the transcript: folded work, steps, diffs, Markdown, the live line, the queue | §9.4 to §9.9, §15 |
| #455 | #472 | the composer, attachments, the tray and the four popovers | §9.1, §9.12 |
| #456 | #473 | the context inspector, now the meter's card | §9.19 |
| #457 | #475 | the question card, problem buttons, the shell and aside cards | §9.10, §9.11, §9.17, §9.18 |
| #458 | #477 | several sessions and projects, search, notifications, the dock badge, the empty session | §9.16, §13 |
| #459 | #465 | the io capability's record of a session's writes, with revert | [sessions.md](sessions.md) |
| #460 | #474 | the review pane: Steps and Changes | §14 |
| #461 | #470 | the keymap, the menu bar, the palette, the Help window (a sheet now) | §6, §9.13, §10 |
| #462 | #476 | the Settings window (a sheet now) | §10 |
| #463 | #481 | the icon set, the light theme, a reference for every board | §4, §5, §11 |
| #469 | #480 | a generated third-party notices file for each shipped binary | §10 (About) |
| #478 | #479 | `just deny`: the zbus advisories ignored until 2026-11-18 | `deny.toml` |
| #464 | this | the docs: this file, `frontends.md`, `architecture.md`, the backlog | |

The first design was a canvas of eleven mockup boards, dark and light; the
screenshot tests replaced them (§11). A change to what the app draws changes
this file, the code and its screenshot references together, as
[tui.md](tui.md) is the TUI's spec.

The app is the fourth frontend. It depends on `sdk/` and `capabilities/`
only, as `clients/acp` does, never on `clients/cli`; it is drawn by GPUI
through `gpui-kit` (pinned exactly, as in Coco), all Rust, no web view.
[frontends.md](frontends.md) holds: every frontend shows a turn the same
way, and the words every client says come from `agent::present`.

## 1. Goals

1. The best day with a local coding agent, designed for a window, not a
   terminal carried into one.
2. What only a window can give: several sessions at once, a review of what
   changed, choosing without leaving the conversation, files and images as
   themselves, the system's notifications, menus and windows.
3. The TUI's decisions that were the user's, not the terminal's, kept: the
   words and glyphs of a turn, the esc ladder, `enter` as the one acting
   key, the question card, approvals that never fail open.

## 2. What the terminal decided, and the window undoes

The TUI design solves terminal problems: one session per process, nothing
redrawn once printed, no second column, no pointer, no system. Each shaped
something; the app changes each:

| The terminal's constraint | The TUI's answer | The app's answer |
|---|---|---|
| One session per process | `/resume` | Several sessions at once, grouped by project, each with its live state; the app holds more than one project (§7, §13) |
| Printed rows cannot change | A flat transcript | The work of a finished turn folds to one row, your message and the answer staying in full; steps group under it (§9.4) |
| No second column | `ctrl+o` on the alternate screen | A review pane beside the conversation: Steps, and Changes with per-file diffs, revert, open in editor, commit (§14) |
| A sheet must replace the screen | The one sheet below the input | The tray's facts open popovers, centred in the window; Settings and Help are one sheet over the window (§9.12, §10) |
| Cells cannot show an image | `[Image #N]` chips | Thumbnails in the composer and drag and drop (§9.1), and in the transcript, in a sent message's turn, a thumbnail under the words that opens in the pane (§9.4, §15) |
| No pointer | Hint rows | Links on every path, hover actions on rows, buttons on problems, no hint row (§6, §9.10) |
| No system | The status line | Notifications, a dock badge, a menu bar, `⌘,` settings, window state kept (§6, §13) |

## 3. Principles

1. **One place for the eye.** No header (the strip over the transcript, §7, holds toggles and nothing to read): everything the person acts on
   sits at the bottom with the hand, the composer, its tray and the cards
   above it, and the sidebar names where they are. The one exception is the
   welcome (§9.16): an empty session has nothing to read, so its composer is
   in the middle of the column until the first message goes.
2. **Detail on demand, beside the conversation.** A step is one row; the
   work of a turn is one row once the turn is done (the last one too, unless
   it ended in a problem), with your message and the answer still in full; the pane opens what you click
   without covering what you read.
3. **Choose without leaving.** A popover for a model, a mode, an effort, a
   profile, the context; a window for settings; never a screen that
   replaces the conversation.
4. **One key grammar** (§6), everywhere; the mouse does what a key does and
   never more; nothing is mouse-only or hover-only.
5. **One icon, one meaning** (§5), the TUI's meanings. Colour always comes
   with an icon or a word.
6. **State stays visible and live.** Project and branch as the sidebar's
   group header; mode, model, effort, profile and the meter in the tray;
   each session's state beside its name; what the next request carries
   in the meter's card.
7. **No rule exists only in the app.** Every setting, rule and word the app
   uses is the SDK's, so the TUI reaches the same with a key or a command.
   What only a window can do is listed in §12.

## 4. Tokens

The TUI's tokens (tui.md §4) with the surfaces the terminal could not paint
given their values, on Coco's ground so the two apps sit together. Every
colour is a token; nothing else names a colour (a test enforces it, as in
the TUI).

| Token | Dark | Light | Role |
|---|---|---|---|
| `bg` | `#161719` | `#fafafa` | The window and the transcript |
| `sunk` | `#111214` | `#f2f2f3` | The sidebar, the pane, a window's title bar |
| `surface` | `#1c1d20` | `#ffffff` | A card, the composer, a popover, inputs, fenced code |
| `raised` | white 8% | black 6% | The focused row, hover, the focused choice, the pressed fact; inline code in an answer |
| `line` | `#26282c` | `#e0e0e3` | Every 1 px border, the meter's empty cells, the ink of a title-row button with nowhere to go |
| `text` | `#e3e4e6` | `#2a2b2e` | Labels, typed text, keys |
| `muted` | `#8a8d93` | `#717379` | Paths, descriptions, notices, summaries, inactive tabs |
| `hint` | `#5f626a` | `#9a9ca3` | Meta on the right, placeholders, group headings; the border of the one box that has the keyboard |
| `accent` | `#ff7033` | `#b63c0a` | Lulu orange: `❯`, `▌`, `›`, `⠋`, `⊙`, the active tab, the meter, the primary button, the current session's bar; a link in an answer |
| `accent_soft` | accent 16% | accent 12% | Search matches, the Needs you count |
| `glint` | `#ffc6a8` | `#f2905e` | The light that crosses the live line's word, and a running session's title in the sidebar |
| `ok` / `warn` / `err` | `#8fc26b` / `#e0b24a` / `#ff5c5c` | `#3f8f2f` / `#a66f00` / `#d92d20` | Done, needs attention, failed; `warn` is also a session waiting on you, and a session whose folder has changes not committed (its git icon) |
| `ahead` | `#a78bfa` | `#7c3aed` | The git icon of a session whose folder is clean with commits not yet pushed (§7); the tool definitions in the context meter's card (§9.19) |
| `mode_manual` / `mode_auto` / `mode_bypass` | `#b5d46a` / `#5b9cff` / `#ff5c5c` | `#5e7f12` / `#2563eb` / `#d92d20` | The permission mode's icon and word |
| `tag_path` / `chip_image` / `chip_paste` | `#86aaf5` / `#f2c4a2` / `#7fcfc8` | `#1e4ed0` / `#7a3514` / `#146e68` | Typed text's colours (tui.md §9.1); the meter card's messages are `tag_path` |
| `diff_*`, `sign_*` | from `ok` and `err` at 12% and 32% | the same at 10% and 28% | Row and word tints and the sign cell |
| `scrim` | black 35% | black 20% | What an overlay dims the project with (§9.12) |
| `shadow` | black 45% | black 18% | The shadow under a notification and a menu (an overlay's is `Tokens::shadow()`, §4) |
| `trace_edge()` | `hint` 55% | `hint` 55% | The Trace view's edges and ports at rest (§16) |
| `trace_frame()` | `hint` 55% | `hint` 70% | The dashed border of a turn's frame in the Trace view (§16) |
| `tile_fill(c)`, `rim(c)` | `c` at 14% and 55% | the same | A Trace node's tile (its kind's colour), a wait's fill and rim (§16) |
| `trace_thinking()` | `ahead` 45% | `ahead` 45% | A request's time before it wrote, the lighter of a model bar's two tones at Far in the Trace view (§16) |
| `theme::ghost(e)` | the element at 45%, whole under the pointer | the same | The Trace view's timeline under two turns (§16) |
| `still_line()` | `accent` 45% onto `bg`, opaque | the same | The running line held still, full width (§7) |
| `running_band()` | `accent` 0% → `accent` → `glint` → `accent` → `accent` 0% | the same | The running line's band, four two-stop gradients (§7) |
| `rail_fade(c, step)` | `c` at 25%, 50%, 75% | the same | A dot of the turn rail one, two and three dots from an open end of its window (§7) |
| `syn_*` | | | Syntax colours, from gpui-component's highlighter theme mapped to these tokens |

**The mark.** Lulu's mark is a round neuron: a rounded-square soma with six
round limbs (two up, two sideways, two down) and two upright pill eyes, drawn
as a thick outline round a dark body. Its orange (`#ff7033`) is the brand's, not
the accent's: it stays the same whatever accent the person picks (it is also
the Lulu preset's dark accent and the app icon's tile, `#161719`, its dark
ground, and `presets.rs` reads both values from `theme/brand.rs`, where the
mark's colours are named). It is drawn as three stacked
one-colour layers in one box (`views/brand.rs`; the drawings are
`assets/brand/mark-outline.svg`, `mark-body.svg` and `mark-eyes.svg`; they
share one tight view box and so one aspect, 560 × 440), each tinted by a
colour of `theme::brand::Mark`, so it follows the set. Two looks, by where it
is:

| Look | Outline | Body | Eyes | Where |
|---|---|---|---|---|
| Outlined, dark set | orange | orange 15 % over the ground (the icon's brown, `#3a2218`, on its tile) | orange | the welcome (§9.16) |
| Outlined, light set | orange | orange | ink (`#161719`) | the welcome (§9.16) |
| Icon | as the dark set, on the tile `#161719`, in either set | | | About (§10) |

The running line's critter is not this drawing but the same shapes drawn
solid and moving, a scene for each phase of a turn (§5): it is drawn by
`views/live_mark.rs` from the motion in `src/scene.rs`, in the four colours of
`theme::brand::Cast` (the brand's orange; the line's ground, in which the eyes
and what a prop has cut out of it are drawn; `text`; `muted`).

The app icon (`assets/icon.svg`, which `icon.png` is drawn from, 1024 px with
100 px of margin round a 824 px tile) is the icon look on that tile; the
bundle's Dock, Finder and notification icons are made from it (`just bundle`).

The three other presets are colour sets of the same roles, each taken from a
published palette. Each gives the nineteen palette roles of the table above
(`bg` to `chip_paste`, with `mode_bypass` its own role though a preset gives
it `err`'s value); the tints (`raised`, `accent_soft`, the diff and sign
tints, `scrim`, `shadow`) follow from them by the rule of the table, the same
for every preset. The Dark and Light columns say where each value comes from:
(d) the palette holds no such tone, so it is derived from `bg` by the background rule under Theme (`sunk` and `surface`); (s) the palette's own
colour, stepped darker to reach 3:1 on its ground (the floor for a status
colour drawn as a graphic); (g) the glint, the accent's lightness raised by
+0.23 in dark and +0.28 in light, hue and saturation kept. Each preset's
accents follow its table: the first is the preset's own, and the Accent
choice offers the rest (dark / light).

**Tokyo Night** and Tokyo Night Light: MIT, Copyright (c) 2018-present Enkia,
https://github.com/tokyo-night/tokyo-night-vscode-theme (`README.md`,
`themes/tokyo-night-color-theme.json`,
`themes/tokyo-night-light-color-theme.json`, `LICENSE.txt`).

| Token | Dark | From | Light | From |
|---|---|---|---|---|
| `bg` | `#1a1b26` | editor.background | `#e6e7ed` | editor.background |
| `sunk` | `#16161e` | sideBar.background | `#d6d8df` | sideBar.background |
| `surface` | `#202330` | list.activeSelectionBackground | `#f3f3f6` | (d) |
| `line` | `#2b2b3b` | tree.indentGuidesStroke | `#c1c2c7` | panel.border |
| `text` | `#c0caf5` | variables, terminal white | `#343b58` | editor foreground |
| `muted` | `#9aa5ce` | Markdown text | `#4a5272` | input.placeholderForeground |
| `hint` | `#565f89` | comments | `#868891` | editorCodeLens.foreground |
| `accent` | `#7aa2f7` | blue | `#2959aa` | blue |
| `glint` | `#dde7fd` | (g) | `#81a5e1` | (g) |
| `ok`, `mode_manual` | `#9ece6a` | green | `#385f0d` | green |
| `warn` | `#e0af68` | yellow | `#8f5e15` | yellow |
| `err`, `mode_bypass` | `#f7768e` | red | `#8c4351` | red |
| `ahead` | `#bb9af7` | magenta | `#5a3e8e` | magenta |
| `mode_auto`, `tag_path` | `#7dcfff` | cyan | `#0f4b6e` | cyan |
| `chip_image` | `#ff9e64` | orange | `#965027` | orange |
| `chip_paste` | `#73daca` | green (terminal) | `#33635c` | green (terminal) |

Accents: Blue `#7aa2f7` / `#2959aa`, Purple `#bb9af7` / `#5a3e8e`, Cyan
`#7dcfff` / `#0f4b6e`, Teal `#73daca` / `#33635c`, Orange `#ff9e64` /
`#965027`, Green `#9ece6a` / `#385f0d`.

**Catppuccin** (Mocha and Latte): MIT, Copyright (c) 2021 Catppuccin,
https://github.com/catppuccin/palette (`palette.json`, `LICENSE`).

| Token | Dark | From | Light | From |
|---|---|---|---|---|
| `bg` | `#1e1e2e` | base | `#eff1f5` | base |
| `sunk` | `#181825` | mantle | `#e6e9ef` | mantle |
| `surface` | `#313244` | surface0 | `#f7f8fa` | (d) |
| `line` | `#45475a` | surface1 | `#ccd0da` | surface0 |
| `text` | `#cdd6f4` | text | `#4c4f69` | text |
| `muted` | `#a6adc8` | subtext0 | `#5c5f77` | subtext1 |
| `hint` | `#6c7086` | overlay0 | `#8c8fa1` | overlay1 |
| `accent`, `ahead` | `#cba6f7` | mauve | `#8839ef` | mauve |
| `glint` | `#ecdefc` | (g) | `#d7bdfa` | (g) |
| `ok`, `mode_manual` | `#a6e3a1` | green | `#3f9e2a` | green `#40a02b` (s) |
| `warn` | `#f9e2af` | yellow | `#c27b19` | yellow `#df8e1d` (s) |
| `err`, `mode_bypass` | `#f38ba8` | red | `#d20f39` | red |
| `mode_auto`, `tag_path` | `#89b4fa` | blue | `#1e66f5` | blue |
| `chip_image` | `#fab387` | peach | `#f15901` | peach `#fe640b` (s) |
| `chip_paste` | `#94e2d5` | teal | `#179299` | teal |

Accents: Mauve `#cba6f7` / `#8839ef`, Blue `#89b4fa` / `#1e66f5`, Pink
`#f5c2e7` / `#ea76cb`, Peach `#fab387` / `#fe640b`, Teal `#94e2d5` /
`#179299`, Green `#a6e3a1` / `#40a02b`. Where an accent sits under 4.5:1 on
its ground (Latte's blue, pink, peach, teal and green; Flexoki's light cyan
and dark blue), the Accent choice draws it stepped, as it draws any typed
accent.

**Flexoki** (Dark and Light): MIT, Copyright (c) 2023 Steph Ango,
https://github.com/kepano/flexoki (`README.md`, `LICENSE`), with the author's
request for attribution at https://stephango.com/flexoki.

| Token | Dark | From | Light | From |
|---|---|---|---|---|
| `bg` | `#100f0f` | black | `#fffcf0` | paper |
| `sunk` | `#0c0c0c` | (d) | `#f2f0e5` | base-50 |
| `surface` | `#1c1b1a` | base-950 | `#fffef8` | (d) |
| `line` | `#282726` | base-900 | `#e6e4d9` | base-100 |
| `text` | `#cecdc3` | base-200 | `#100f0f` | black |
| `muted` | `#878580` | base-500 | `#6f6e69` | base-600 |
| `hint` | `#575653` | base-700 | `#9f9d96` | base-400 |
| `accent` | `#ce5d97` | magenta-400 | `#a02f6f` | magenta-600 |
| `glint` | `#e9b7d1` | (g) | `#db83b5` | (g) |
| `ok`, `mode_manual` | `#879a39` | green-400 | `#66800b` | green-600 |
| `warn` | `#d0a215` | yellow-400 | `#ad8301` | yellow-600 |
| `err`, `mode_bypass` | `#d14d41` | red-400 | `#af3029` | red-600 |
| `ahead` | `#8b7ec8` | purple-400 | `#5e409d` | purple-600 |
| `mode_auto`, `tag_path` | `#4385be` | blue-400 | `#205ea6` | blue-600 |
| `chip_image` | `#da702c` | orange-400 | `#bc5215` | orange-600 |
| `chip_paste` | `#3aa99f` | cyan-400 | `#24837b` | cyan-600 |

Accents: Magenta `#ce5d97` / `#a02f6f`, Purple `#8b7ec8` / `#5e409d`, Orange
`#da702c` / `#bc5215`, Cyan `#3aa99f` / `#24837b`, Blue `#4385be` / `#205ea6`.
Magenta is the accent because it is the one Flexoki hue no role uses: with
cyan, a keyword and a string would be one colour in fenced code.

- **Type**: one face for the window and one for code, in a scale of six
  slots (`theme::Slot`), each a size with its line; a view asks for a slot
  (`theme::Type`) and never writes a size, a line, a face or a weight (a
  test fails on one outside `theme.rs` and `theme/`). Inter (Coco's face; embedded, as
  Coco embeds it) is the window's face unless `app.appearance.font` names
  another (see Theme, below): `Title` 18/24 (an answer's h1, a sheet's
  title), `Heading` 16/22 (h2, a settings section), `Filter` 15/20 (the
  palette's and the Files dialog's filter, the first and largest thing in
  them), `Body` 14/22 (an answer's prose, your message, the composer, a
  question's words and choices), `Ui` 13/20 (the chrome: sidebar rows, step
  rows, folded work, the tray, settings, the palette's rows, buttons,
  toasts) and `Meta` 12/16 (what qualifies a row: timings, counts, `+1 −1`,
  the branch, section heads, a code block's language, a chip's size). Those
  are the sizes at the default text size, 14; each slot moves with the text
  size (Text size, below).
  Geist Mono is code and nothing else: a path, a command, a diff, a fenced
  or inline span, a hash, a model id, a key in a keycap, drawn one pixel
  under the text it sits in and never under 12 (`Slot::code_size_at`); that the
  TUI drew a thing in cells is no reason for it. Nothing is under 12 px.
  Two weights, regular and medium (`theme::STRONG`; the embedded faces come
  in no other, so a heavier one would draw as medium anyway): medium for
  titles, headings, a row's name beside its value (a step's verb), the
  focused choice and keys; italic for comments and `locked`; underline for a
  field being edited; never dim or blink.
- **Space**: the vertical rhythm is on a 4 px grid (`theme::space`). A row
  the pointer picks (a session, a file, a setting, a menu item) is 32 px
  and a control (a button with words, a toolbar's button with words, a fold
  row, a search field) is 28 px, at the default text size; both grow with the
  text size (Text size, below). An icon-only button holds no text and stays
  28 px. Between sections 24 px, a panel's inset 16 px, a row's
  side padding and a heading's room above its rows 12 px, between a row's
  parts 8 px, between an icon and its word or under a heading 4 px. Inside
  a row, 6 and 10 remain as half steps. A section heading sits 16 px under
  what is above it and 8 px over its first row.
- **Text size**: `app.appearance.font_size` sets the body text, from 13 to 17
  px (`theme::TextSize`; unset is 14, the default), and the size is on
  `Tokens.size` while the window runs. The window is not zoomed. The text and
  the boxes that hold one line of it follow the size; icons, insets, gaps,
  widths and radii do not. A slot is its default size moved by the step from
  14, never under 12 (`Slot::size_at`). Its line is 2 px longer for each pixel
  the text grew and 2 px shorter for each it shrank (`Slot::line_at`), so a
  slot held at the floor keeps its line. Code is one pixel under the text it
  sits in and never under 12 (`Slot::code_size_at`). The rem, which sizes the
  library's inputs and selects, is `Ui`'s size and never under 13
  (`TextSize::rem`). A row (`space::row`) is 32 px up to the default and 2 px
  more for each pixel above it; a control (`space::control`) is 28 px on the
  same rule; a compact box that holds one `Ui` line, the strip's title and a
  session's rename field (`space::compact`), is 24 px on the same rule.

  | Size | Title | Heading | Filter | Body | Ui | Meta | Row | Control |
  |---|---|---|---|---|---|---|---|---|
  | 13 | 17/22 | 15/20 | 14/18 | 13/20 | 12/18 | 12/16 | 32 | 28 |
  | 14 (default) | 18/24 | 16/22 | 15/20 | 14/22 | 13/20 | 12/16 | 32 | 28 |
  | 15 | 19/26 | 17/24 | 16/22 | 15/24 | 14/22 | 13/18 | 34 | 30 |
  | 16 | 20/28 | 18/26 | 17/24 | 16/26 | 15/24 | 14/20 | 36 | 32 |
  | 17 | 21/30 | 19/28 | 18/26 | 17/28 | 16/26 | 15/22 | 38 | 34 |

  Sizes are in pixels, the line after the slash. The config key is not part
  of the copied theme line (Theme, below). Sizes above 17 are not offered,
  and some fixed widths do not follow the size yet (`docs/backlog.md`).
- **Focus**: the one box that has the keyboard draws its border in `hint`;
  every other box `line`. Accent never borders a box. The question card's
  `warn` border and a notification's asks for attention and is not focus.
- **Radius**: 10 px on the composer, cards, popovers, the palette and a
  notification; 8 px on a diff block; 16 px on a starter chip; 6 px on buttons; 4 px
  on rows and inputs; 3 px on keys and thumbnails. The colour pill of Settings ›
  Appearance (§10) is round-ended, its ends half its height. Shadow only under a
  popover, the palette and a notification. Buttons are 28 px tall at the default text size (`space::control(size)`).
- **Theme**: the window's look is one value, `theme::Look`: a colour preset, the person's adjustments to its colours in each colour mode, the font, and the text size (Text size, above; not a colour, so a preset, a reset and an import never change it). It is saved as `app.appearance` in the config (`sdk/config/src/schema/app.rs`, beside `app.editor`; a project's config cannot set it), and an unset look writes nothing. The colour mode is `ui.theme: auto | dark | light`, the setting the terminal reads too. `auto` follows the system, live (`theme::follow_system`, from the window's appearance observer), and `dark` and `light` stay what they are. Settings › Appearance changes all of it: each change is one `Look` put in force in every window at once (`theme::apply`) and saved, and the saved look is put in force at start, before the colour mode is chosen.
- **Presets**: `app.appearance.preset` is `lulu` (the default), `tokyo-night`, `catppuccin` or `flexoki`, each with the dark and light sets of the tables above. Choosing another preset starts over on it: its colours in both modes, every adjustment cleared, the font and the text size kept. Choosing the one already in force changes nothing (the select confirms a re-pick, and Reset is what puts a preset's colours back). `ThemePreset` in the config lists them and `theme/presets.rs` holds their palettes; every test runs over all of them.
- **Adjustments**: `app.appearance.dark` and `app.appearance.light` each hold an `accent`, a `background` and a `foreground` as `#rrggbb`. A value equal to the preset's own is not kept, and an unset one keeps the preset's colour. The page draws each as a pill for the mode on show (dark's while dark is on): a dot of the colour in force, which a press opens into the colour picker (§10), and beside it the box with the colour given. An empty box clears its colour; a colour that is not `#rrggbb` is refused on the status line and the box shows the saved colour again. The Accent select offers the preset's accents, which set both modes: Lulu's are Orange `#ff7033` / `#b63c0a` (the table's own), Blue `#5b9cff` / `#2563eb`, Violet `#a78bfa` / `#7c3aed` and Teal `#7fcfc8` / `#146e68`; `Custom` gives the accent box the keyboard, and leaving the box as it was (`esc`, a press elsewhere, `tab`) puts the select back on the accent in force. Only a background can be refused, and only when its mode cannot serve it: dark needs white text to reach 7:1 on it, so `#595959` and darker are dark, `#959595` and lighter are light, and no text reaches 7:1 on the greys between. Text, the accent and the status colours are never refused: they are stepped, as below, and the pill's dot then shows the colour drawn (`#7189c9` where a typed `#3d59a1` reads too faintly on Tokyo Night), with no sentence under the row.
- **How a set is made** (`theme/derive.rs`, `adjusted`; with no adjustment in a mode, the preset's table is that mode's set, unchanged):
  1. A background replaces `bg`, and `sunk` and `surface` are mixed from it: in dark, `sunk` 22% of the way to black and `surface` 2.6% to white; in light, `sunk` 3.2% to black and `surface` 50% to white.
  2. `text` is the foreground, or the preset's, stepped to 7:1 on `bg`.
  3. When a background or a foreground is given, `muted` and `hint` are `text` faded towards `bg` until they reach a contrast on whichever of `bg` and `surface` `text` reads least on: the text's own contrast there raised to the power 0.62 for `muted` and 0.40 for `hint`, and never under 4.52:1 and 2.6:1. When a background is given, `line` is `bg` 8% (dark) or 12.5% (light) of the way to `text`, cut by a fifth while its contrast with `bg` is over 0.6 times the contrast of `hint` plus 0.4, so a rule stays quieter than `hint`.
  4. `accent` is stepped to 4.5:1 on `bg` and on `surface`. When it is not the preset's own, `glint` is it lightened by 0.23 in dark or 0.28 in light, to at most lightness 0.93.
  5. When a background is given, each status colour is stepped to 3:1 on `bg` and on `surface`.
  6. The tints (`raised`, `accent_soft`, the diff and sign tints, `scrim`, `shadow`) follow by the one rule of the table, for every preset (`Tokens::made`).
- **Stepping**: a colour is moved in HSL lightness by 0.005 at a time, up on a dark ground and down on a light one, its hue and saturation kept, until it reads (white or black at the end). A hue never moves, so the bands below hold for any adjustment.
- **What the tests hold**: in every set, each colour role keeps its hue band: `ok` 70–120°, `warn` 30–50°, `err` and `mode_bypass` 340–12° (across red), `ahead` 245–275°, `mode_manual` 65–120°, `mode_auto` 200–230°, `tag_path` 200–235°, `chip_image` 15–35°, `chip_paste` 165–190°, and Lulu's accent 10–30°. `text`, `muted`, `hint` and `line` keep their order of contrast from the ground, and `sunk`, `bg` and `surface` rise in lightness. `text` is 7:1 or more on `bg`; `muted` and `accent` 4.5:1 or more on `bg` and on `surface`; each status colour 3:1 or more on both. A seeded run over random and edge-case adjustments, for every preset and mode, holds the same floors for each adjustment the rules accept. The default look is the Lulu tables exactly. Three more things are drawn and checked: `tests/screenshots/theme.rs` reads the pixels the boards draw for each preset (the sidebar, transcript, composer and send button are `sunk`, `bg`, `surface` and `accent`), and the Working and States boards check, in each theme, that a done step is `ok`, the running ring `accent`, the thought and the queued row `hint`, the bypass mode, a failed problem and a failed run `mode_bypass` and `err`, and the Sidebar board that a session's git icon is `hint`, `warn` or `ahead` as its folder is clean, changed or ahead and that the light on a running title is `glint`. Every board of §11 is a reference in both. A colour is made in the theme module only: a guard in `theme.rs` flags each constructor in any other source file, gradients included (`linear_gradient(` and `linear_color_stop(`), so the colour picker's ramps are made in `theme/picker.rs`. Every element has the same role in both sets: a token is a role, never a colour, so a view names the token and the theme picks the value; `theme.rs` names each token as a `Role` (so `mode_bypass` and `err`, both red, stay two roles). The system's change reaches the window through `theme::watch_system` (the window's appearance observer, then `follow_system` and a redraw); gpui offers no way to raise that platform event in a headless window, so the test calls `follow_system` and `choose` directly and the observer itself is untested.
- **Font**: `app.appearance.font` is unset for Inter (the embedded face, the default), `system` for GPUI's system UI font, or the name of an installed family. The Font select lists Inter, System and the installed families, which are read once, the first time the page draws (about 100 ms on macOS), never at start. Geist Mono stays the code font: the look does not reach code. A saved family that is not installed at start is left out, Inter is used, and a warning is logged; the name stays in the file, written back with every later change, until another font (Inter included) is chosen. A face with no Medium weight draws the medium parts (`theme::STRONG`) in its nearest weight; nothing heavier than Medium is asked for.
- **Copy and import**: the text form is one line, `lulu-theme-v1:` and compact JSON. It holds the preset, the font (only when it is not Inter) and all six colours as they are drawn, the preset's own where nothing is adjusted, so the line gives the same look after a preset's table changes. Copy puts it on the clipboard and Import reads the clipboard the same way. Importing fails closed: a line over 2,048 bytes, a `lulu-theme-vN:` with N above 1 (refused as newer, however long the number), a version that is not plain digits (`+1`, `01`), text that is not that form or not JSON, a key neither level holds, a preset not listed, a colour that is not `#rrggbb`, or a background its mode refuses, refuses the whole line, and nothing changes. A font that is not installed keeps the font in use, and the status line says so. The colour mode is not in the line.

  ```text
  lulu-theme-v1:{"preset":"tokyo-night","font":"system","dark":{"accent":"#3d59a1","background":"#1a1b26","foreground":"#c0caf5"},"light":{"accent":"#2959aa","background":"#e6e7ed","foreground":"#343b58"}}
  ```
- **Cursor**: the caret in the composer and in a field being edited is a
  7 × 15 block in `accent`, blinking; it and the Terminal tab's cursor
  (§14) are the only things that blink.

## 5. Icons

The TUI's glyphs (tui.md §5) are the app's icons: one meaning each, the
same meaning as the TUI's, drawn as 14 px stroke icons (Lucide shapes,
2 px stroke, from gpui-kit's assets, the few the app adds listed in
`assets.rs`) painted in the row's token, so colour still comes with a shape.
The size is set in pixels (`icons::SIZE`): gpui-component's `small` is 0.875
rem, which is 11.4 px at the theme's 13 px rem. `icons.rs` is the one place an
icon is named: a view asks for a `Glyph` (a meaning the TUI draws as a
character; `Glyph::shape` and `Glyph::role` are the table below) or a `Chrome`
icon (what an icon-only button does; the button paints it) or a `Page` icon
(a section of the Settings or Help sheet), and a test fails
when another module names an icon or an SVG path, so a status icon is never
drawn from a literal elsewhere. Other tests assert the table by identity (each
glyph's shape and `Role`), that no shape carries two meanings (closing,
dismissing and removing are the one cross; the right chevron is the fold's in a list and Forward's in the title row), the send button's states, the
meter's colours, that every icon resolves in the asset source, and, on a drawn
window, that each icon is 14 px wide and high.

| TUI glyph | Icon | Meaning |
|---|---|---|
| `❯` | none; the composer has a round `accent` send button with an up arrow, which is a square Stop while a turn or a `!cmd` runs, and `hint` under a question | the input |
| `▌` | none; a bubble on `surface` at the column's right (§15) | your message |
| `◇` | sparkles, `hint` | reasoning |
| `✓` | check in a circle, `ok` | done |
| `⠋` | a ring arc turning, `accent` | a running session (its row in the sidebar has no ring: the light crosses its title, §7) |
| `⊙` | the same ring, `accent` | a step running |
| `✗` | x in a circle, `err` | failed |
| none | an exclamation mark in a circle, `err` | faulty: a thing that is broken now (an MCP server that failed), not a step that ended; not the cross, which in a list reads as remove |
| `⊘` | a question mark in a circle, `warn` | waiting on you |
| `⊘` | pause in a circle, `hint` | stopped by you |
| `▲` | a triangle with a mark, `warn` | stopped early; a problem that is not a failure |
| `↻` | a counter-clockwise arrow, `hint` | draft rejected and retried |
| `→` | info in a circle, `muted` | a notice |
| `›` | none: the focused row is `raised` alone | focus |
| `●` `◆` `▲` (modes) | a shield with a check (default), a bolt (auto), a shield with a slash (bypass), each in the mode's token | the permission mode |
| `▸` `▾` | a chevron, right or down, `hint` | folded, unfolded; the down chevron also marks the strip's title as a menu (§7) |
| `└` | a 2 px `line` rule down the left of the sub-rows | a step's output |
| `↳` | a corner-down-right arrow, `hint` | a queued message |
| `◔` | a ring, 14 px with a 2 px stroke: a `hint` track, the used share filled from the top, clockwise, in `accent`, `warn` past the proactive mark | the context meter |
| none | a rectangle with a rule down its left (Lucide `panel-left`), `hint` | the sidebar's toggle (§7) |
| none | a rectangle with a rule down its right (`panel-right`), `hint` | the review pane's toggle (§7) |
| none | three dots (`ellipsis`), the button's colour | a session row's menu (§7), drawn where the row's slot is |
| none | a trash can (`trash`), `err` in the menu | Delete a session (§7) |
| none | a folder (`folder`), the button's colour | Reveal a session's folder (§7) |
| none | a folder, closed (`folder`) or open (`folder-open`), `muted` | a project's header, collapsed or open (§7) |
| none | a git branch (`git-branch`), `hint` | the branch in the strip (§7) |
| none | the same branch, `hint`, `warn` or `ahead` | a session's git status at the right end of its row (§7): clean, changed and not committed, or clean with commits not pushed; a state that needs you takes the slot instead |

- **The live line shows the critter, not the ring.** In the row of the live
  area (`Running · 17s · 3.1k tokens`, §9.4) the ring's place is taken
  by the mark (§4), 44 px wide, doing a little scene for the phase the turn is
  in; the ring stays everywhere else it is drawn: a step running, the Trace
  view's nodes and an aside's card. The scene's
  box is 53 × 41 px (the stage, 680 × 520 units round the mark's 560 × 440,
  so the critter never shifts when the phase changes and its props have room
  to reach out), set at the line's left in a column 46 px tall, so the line
  grows from 22 to 46 and the word and the time are centred on the critter's
  middle, not on the box (`transcript::live::mark_slot`; a test reads the
  mark's size and middle on the Working board). The phase's word comes after
  it, 10 px on, as before.
- **The scenes** (`src/scene.rs`, one for each `Phase`; each is flat
  one-colour layers that only move, turn, scale and fade, so nothing morphs):

  | Phase | Scene | Loop |
  |---|---|---|
  | Reading | open book; the eyes run along three lines, a step lower each, then a page turns | 3.2 s |
  | Thinking | eyes up, a scratch of the head, thought dots rising into a bulb | 3.2 s |
  | Writing | a pencil scribbles three lines on a pad, then looks up, pleased | 3.0 s |
  | Calling | rummages in a toolbox, bits fly out, lifts the tool for the verb | 3.0 s |
  | Running | a hammer on a peg, twice a loop, sparks on each hit | 2.0 s |
  | Compacting | a carton drops in and is pressed flat, puffs, slides away | 2.8 s |
  | Hook | fishing: a rod and a bobber, a nibble | 3.0 s |
  | Working | jogs on the spot | 2.0 s |

  Calling's tool is picked by the verb the call declares (`Phase::Calling`,
  the tool's `ToolDisplay` verb): `Read` and `Use` (a skill) a page; `Create`
  and `Edit` a pencil; `Run`, `Load` and `Call` a wrench; `Search`, `Map`,
  `Detect`, `Describe`, `Recall` and `List` a magnifier; `Fetch` and `Get` a
  globe. A call that declares no verb (an MCP tool, whose label needs its
  arguments) or one this table does not know takes the wrench: a tool is a tool
  (`scene::Tool::for_verb`; a test pins that every verb of `ToolIdentity`
  has an entry). The Hook scene is the same whatever word the plugin gives
  (`Formatting`). A reply that began and has delivered nothing for 10 s
  (`Phase::Quiet`, from `StreamQuiet`; never from Reading) is the word
  `Calling` with the wrench, as no tool is known, and its line adds what may be
  going on and for how long after the time and the tokens: `42s · 1.2k tokens ·
  writing a tool call, no output yet 14s` (`present::QUIET_CALL`; pinned by a
  unit test on the line's text, not by a board).
- **The scene is a pure function of time.** Each scene is its layers placed at
  a position (0 to 1) in its loop, from eased keyframes (`scene::pose(scene,
  ms)`: the same time is the same picture whatever was drawn before it) and
  runs from the start of its phase, so every phase begins at the start of its
  scene (`Conversation::scene_ms`: the age of the word, and again from nothing
  when a call with another verb replaces the call being written, which keeps
  the word `Calling` and so its age and the light on it: the page is not
  swapped for a pencil in the hand, the pencil's scene begins). A layer is one
  drawing in one colour given a scale, a turn and a move about its pivot, and an
  opacity; the critter is nine layers (six limbs behind, the soma, the open
  eyes and the shut ones, one of the two drawn), squash and stretch are the
  soma's alone (it and the eyes scale about its bottom centre and each limb is
  moved so that its root stays where the soma's edge went), and a limb's end is
  moved to a target (a hand disc over what it holds). Its shapes are filled
  polygons, strokes included (a line is a capsule, an arc a band), all a layer's
  together under the non-zero rule, painted as one path with the layer's colour
  and opacity and clipped to the stage, so that a carton dropping in from
  above comes in at the stage's top.
- **Frames and still frames.** The scenes want a faster beat than the
  window's tick (80 ms), so the critter, like the running line (below), asks
  for frames: it is a view of its own (`views::live_mark::LiveMark`), mounted
  cached in the shell over the session, which paints the scene into the box
  the session laid out for it (the session reports the box's place as the line
  is laid out, `Workspace::live_slot`, and takes it away as it is drawn again;
  a box laid out somewhere other than where the critter was last painted asks
  the view to paint again),
  so a frame of the critter draws it and the shell around it and never the
  session. It asks for the next frame by the running line's rule
  (`run_line::moves`: a turn runs in the session in front of the active window,
  on a moving clock, with no less motion asked for). A held clock, less motion
  asked for (`App::reduce_motion`, which the ring does not honour and the
  critter does) and a window behind another draw the scene's one **still
  frame** instead (the position `Scene::rest` names: Reading 0.12, Thinking
  0.72, Writing 0.42, Calling 0.75, Running 0.27, Compacting 0.6, Hook 0.3,
  Working 0.125) and ask for none; a question takes the line's place and the
  critter with it. The body is always the brand's orange, the eyes cut out in
  the row's ground (`bg`), props in `text` and furniture in `muted`, so it reads
  in every preset, light and dark.
- **The ring turns with the window's tick**, not with an animation of its
  own: one turn in eight ticks of 80 ms (`Workspace::tick`, as the TUI's
  spinner), only while a turn runs, because a library animation asks for a
  frame at the display's rate and draws the whole window each time. On a held
  clock or in a card that is only drawn, it stands still. A session's row in
  the sidebar has no ring: the same tick moves a light across its title (`glint`,
  below and §7), and the shell draws the sidebar only for a step of that light
  (§13). Two things do not move with the tick: the band of the running line
  over the content (§7), which at the tick would step a twenty-eighth of the
  column at a time and read as a stutter on a wide window, and the critter.
  They ask for frames continuously, as only the neurons under an empty session
  (§9.16) also do, and each is kept small: the band is a view of its
  own (`run_line::RunLine`), mounted cached in the shell over the strip's
  rule, so a frame draws it, the shell around it and nothing of the session; it asks for the next frame
  only while the session in front runs a turn in the active window on a moving
  clock, and never on a held clock or when GPUI reports that less motion is
  asked for (`App::reduce_motion`; gpui-pre 0.3.9 does not read that from the
  system, [backlog](../backlog.md)). Measured headless on a debug build, with
  sixty sessions in the sidebar, a second of a running turn draws the line, the
  critter and the shell at the display's rate and the session only at the tick:
  in a 1440 px window, with the line still (the tick alone) the line, the shell
  and the session are drawn 13, 15 and 15 times in 14 frames that took 14.0 ms
  (the worst 1.9 ms); with the band at 60 Hz 72, 73 and 13 times in 60 frames,
  40.3 ms (worst 1.7 ms); at 120 Hz 132, 134 and 14 times in 120 frames, 63.3 ms
  (worst 1.5 ms). A frame is timed whole, the clock moving on, what it wakes
  and the draw after it; a frame of the line costs about 0.6 ms and a tick's
  about 1 ms, which draws the session too; the critter's frame is one more view
  of that size (`only_the_line_asks_for_frames`, `-- line` in the screenshot
  tests). The line asks for frames rather than running a 16 ms timer of its
  own: any notification draws every view on the way from the window's root to
  the one notified, so what a frame costs is decided by where the line hangs,
  not by what wakes it. It hangs in the shell, as the last child of the column
  under the strip, and not in a view of its own beside a cached shell: a cached
  view drawn again draws every cached view inside it again, so the session in
  front would be drawn for every step of the light on a running title in the
  sidebar, which the sidebar's rule (§13) forbids. Its cost is therefore the shell's draw at
  the display's rate while a turn runs in front; a cached sidebar would take it
  down to the line's own ([backlog](../backlog.md)).
- **The light** (`glint`) is a window of three letters in the `glint` colour
  that moves from the first letter of a text to past the last, then comes round
  again (`glint::head`, `glint::lit`: one pure rule for both users). On the live
  line's word it starts when the word changes and rests seven steps; on a running
  session's title in the sidebar it starts at the first letter with each turn,
  moves a letter at each 80 ms tick and, once it has crossed the title, rests
  forty-one ticks (about three seconds). It shows nowhere else: not on a session
  that waits, a title being renamed, a held clock, the `⌃⇥` chooser (which
  has no title to light: a running session has the git icon there).
- **The meter** is `icons::meter`, a ring drawn on a canvas (a `PathBuilder`
  stroke along `icons::ring_arc`): its fill is `accent` and `warn` past the
  mark, and the figure beside it is `warn` past the mark too.
- **The send button** is `icons::send_look`: 30 px round; Send an up arrow in
  `accent`, Stop a square in `accent` while a turn or a `!cmd` runs (so a
  click does not send while a `!cmd` runs between turns; `enter` still does),
  and `hint` and inert
  whenever a question waits (a running turn's, or the pane's own run).
- **Controls that are not a meaning of the TUI** are `Chrome`, each with a
  shape no glyph uses, painted by the control: a search field's magnifier,
  the plus (`Chrome::Add`: the sidebar's new session, Add plugin, and the
  composer's `+`), the two panel toggles (a rectangle with a left rule for
  the sidebar, with a right rule for the review pane, `hint`), open in editor,
  copy (a path, a session's id, or a theme), edit (a queued message, and **Rename** in a
  session's menu: the one pencil), remove, close, a pasted text's file, a
  starter's arrow (`accent`), and the
  session row's own (#517; the table above): `Chrome::More`, `Delete`, `Folder`,
  `FolderOpen` and `PaneToggle` (Trash, Folder and FolderOpen, the open folder of a project's header, are added in `assets.rs`), the
  window corner's (§7): `Chrome::OpenWorkspace` (a folder with a plus),
  `Settings` (a gear) and `Help` (a badge with a question mark, apart from the
  circled one that waits on you), Lucide's `folder-plus`, `settings` and
  `badge-question-mark`, added in `assets.rs`, and the
  archive's (#536): `Chrome::Archive` (a box), `Restore` (the box with an arrow
  out of it), `Back` (a left arrow, the Archived view's way back), `View` (the
  view menu's sliders, at the right of the search) and `Checked` (the view in
  use, in that menu) and `Time` (By time's calendar, in that menu; Lucide's, added in `assets.rs`), and the
  pin's (#539): `Chrome::Pin` (a pin: the Pinned section's heading and the
  row menu's Pin) and `Unpin` (the pin struck through: Unpin), Lucide's `pin`
  and `pin-off`, added in `assets.rs`. `▸ N more` and
  `▾ Show fewer` use the fold's chevrons, right while the list is folded to the
  newest six and down once it lists all, as a turn's do. (The list folds; a
  project collapses, and shows it with its folder, not a chevron.)
  The appearance's (Settings › Appearance): `Chrome::Import` (a download arrow,
  `download`, added in `assets.rs`) brings a theme in from the clipboard. It
  shares `Copy` (which copies a theme) and `Revert` (which puts a preset's
  colours back) with the controls above, each keeping its one meaning: copy,
  put back. `Chrome::Latest` (a down arrow) is the transcript's way back to the end once the reader scrolled up (§9.4).
  The title row's (§7): `Chrome::HistoryBack` and `HistoryForward` (Lucide's
  `chevron-left` and `chevron-right`, gpui-kit's own), `hint`, and `line` while
  there is nowhere to go; Forward's chevron is the fold's too (the one shape
  two meanings share, apart from the cross), since one is a row in a list and
  the other a button in the window's title row.
  The tray's (§7): `Chrome::Effort` (a brain, Lucide's `brain`, added in
  `assets.rs`) before the reasoning's words, in `muted`; the profile takes
  its Settings section's icon (`Page`, `user-round`), the same meaning; the provider and the
  model take the fold's down chevron, as the strip's title does, to say a
  press opens a menu, and a provider that does not work takes
  `Glyph::Faulty` (the circled `!` in `err`), as an MCP server that failed
  does.
  The Add menu's (§9.1): `Chrome::Attach` (a paperclip, Lucide's
  `paperclip`, added in `assets.rs`) for Add files or photos; Add folder
  takes `Chrome::Folder`, Slash commands the Commands section's slash in a
  square, Skills the Skills section's scroll and Plugins the Plugins section's
  piece (`Page`, the same meanings), and a submenu's chevron is the fold's `▸`.
  A secret's box (§9 "The Settings sheet"): `Chrome::Reveal` (an eye,
  Lucide's `eye`, gpui-kit's own) shows what was typed and
  `Chrome::Conceal` (the eye struck through, `eye-off`) masks it again.
  The tick in a checked box is 10 px.
- **A section of the Settings or Help sheet** has an icon before its name in
  the section list, `icons::Page` (the shape of what the section holds; each
  shape is used by no other meaning), 14 px like every icon, in the row's text
  colour (`muted`, and `text` on the current section). Settings: Providers
  `server`, Defaults `cpu`, Effort and thinking `gauge`, Context `chart-pie`, Permissions `lock`, Security `shield`,
  Profiles `user-round`, Capabilities `blocks`, MCP servers `plug`, Web search
  `globe`, Editor and notifications `bell`, Appearance
  `palette`, Logs and telemetry `logs`. Help: Keys `keyboard`, Commands
  `square-slash`, What each tool does `wrench`, About Lulu `book-open` (Lucide,
  added in `assets.rs`). The groups' headings carry no icon, and neither do the
  headings over a search's results, which are labels of what was found and not
  the list's rows.
- **The view switch** in the strip (§7, §16): `Chrome::ViewChat`, Lucide's
  `messages-square` (two bubbles; the single bubble is your message's node),
  and `Chrome::ViewTrace`, `workflow` (two nodes joined by a line), both added
  in `assets.rs`.
- **A node of the Trace view** (§16) has the icon of its kind,
  `icons::Kind`, in a tile of the kind's colour at 14 % (`Tokens::tile_fill`;
  your message's tile is `raised`), the icon in that colour. Where the window
  already has a shape for the same meaning the kind takes it from the glyph or
  the section that owns it (`Kind::owner`), so no shape gains a second
  meaning; the test that no shape carries two meanings checks that each
  owned shape is its owner's and that the kinds' own shapes are no one
  else's. A call's kind comes from its tool's identity, never its name.

  | Kind | Icon (Lucide) | Colour | Shared with |
  |---|---|---|---|
  | You | `message-circle` | `text` on `raised` | new |
  | Prompt (what a request was sent, where it changed) | `file-sliders` | `chip_paste` | new |
  | Request | `cpu` | `ahead` | Settings › Defaults |
  | Thinking | `sparkles` | `ahead` | the reasoning glyph |
  | Text, the answer | `text-align-start` | `accent` | new |
  | Draft | the counter-clockwise arrow | `hint` | the rejected draft's glyph |
  | Read | `file-text` | `tag_path` | new |
  | Search (`text_search`, `ast_search`) | `text-search` | `tag_path` | new |
  | Write, edit | `file-pen-line` | `tag_path` | new |
  | Run (`bash`, `wait`, `stop`, your `!cmd`) | `square-terminal` | `tag_path` | new |
  | Web (search and fetch) | `globe` | `tag_path` | Settings › Web search |
  | MCP (no identity) | `plug` | `tag_path` | Settings › MCP servers |
  | Skill | the scroll | `tag_path` | Settings › Skills |
  | Any other call | `wrench` | `tag_path` | Help › What each tool does |
  | Fold | `layers` | `tag_path` | new |
  | Waiting | the circled question mark | `warn` | the waiting-on-you glyph |
  | Hook | `webhook` | `hint` | new |
  | Nudge (lulu speaking to the model on its own) | `reply` | `accent` | new |
  | Setting (the model, a setting, the tools changed) | `sliders-vertical` | `chip_paste` | new |
  | Context (a compaction, a shed, a cut) | `fold-vertical` | `chip_paste` | new |
  | Not placed (what the trace could not place) | `circle-dashed` | `hint` | new |
  | End | the circled check, the circled cross, the pause, the triangle | the glyph's | done, failed, stopped by you, stopped early |

The sidebar uses the same icons for a session's state. Every icon-only
button (new session, close the pane, edit or remove a queued message, open
in editor, copy) has an accessible label.

## 6. Keys, the mouse, the system

The grammar is tui.md §6 with the platform modifier: `⌘` where the TUI
says `ctrl`. `esc` is the same ladder; letters filter where a list has a filter
(§9.12 says which) and jump to a row elsewhere; `enter` is the one key that
acts on the focused row. New to the app: `⌘N` a session in the
current project, `⌥⌘N` one in a worktree of its own (§7), `⌘O` open a project, `⇧⌘F` search sessions, `⌘1…9`
switch session, `⇧⌘O` the review pane, `⌃`` the Terminal tab (§14), `⌘⏎` commit from the Changes tab,
`⌘[` and `⌘]` Back and Forward along the sessions that were in front (§7),
`⇧⌘T` the Trace view and back (§16; on its plane, once a press gave it the
keyboard, `=` and `-` step the zoom and `0` fits the turn, plain keys, since
`⌘=`, `⌘−` and `⌘0` are the text size; `↑↓` and `←→` move the choice,
which the pane shows at once when it is open beside the plane,
`enter` opens it in the pane, `/` searches the nodes, and `esc` clears a
span marked on the timeline, then closes the pane, then clears the
choice, then walks the composer's ladder, then goes back to the chat),
`⌘U` add files or photos to the message (§9.1), `⌘,` settings, `⌘=` larger text, `⌘−` smaller text and `⌘0` the default
text size (the View menu's three items; they work over Settings too, §10),
`⇧⌘A` archives the session in front, `⌃⇥` and `⌃⇧⇥` cycle the
open sessions in the order they were last in front (§7), `⌘W` closes the Settings or Help sheet when one is up, else the palette, the composer's `/` or `@`
list, the meter's card, a tray popover, the pane's top layer (the commit dialog, the revert question, its
search) or the pane, then the session in front (the window, when it is the
only one and has said nothing), in that order, `⇧⌘W` the project of the
session in front with its sessions. The sheet has a short
ladder of its own: in Settings `esc` clears the search field (below), then closes
the colour picker with the colour it shows kept (§10), then closes the Protocol or
Engine list that is open, then answers an open delete question (Keep), then leaves the field that
has the keyboard (saving it, as any leaving does), and then closes the sheet,
so with none of those open the first one closes it; a widget with an `esc` of its own
takes it first. `⌘W`, the `×` and a press on the scrim close
the sheet at once, saving a field mid-edit as leaving it does. While it is up
its keys are its own: `⌘,`, `⌘W`, `esc`, `⌘Q` and the menu bar's Settings, Help
and About still work, and the conversation's chords (`⌘1…9`, `⌘N`, `⌘O`, `⌘K`,
`⌘B`, `⌘[`, `⌘]`) are not heard (the sheet is drawn outside the window's key
context), and
`⌘Q` goes through the session's quit guard (§9.12). Opening a sheet closes the
overlays that are up first (§9.12). In
Settings and Help `esc` clears the search field and then closes (§10). Keys are spelled the way the menu
bar spells them (`⇧⌘F`, `⇧⌘O`): one spelling, derived from the stroke.

There is no hint row under the composer. A window is discoverable in three
ways the terminal lacked, and the app uses all three:

- **The menu bar**: every key of the window as an item. Built with GPUI's `set_menus` (`menus.rs`):
  gpui-component's `NativeMenu` is a pop-up for a context menu, not the
  bar. An item asks for the same action the key does (`keymap::Do`), so the
  system draws the key beside it and the two cannot disagree. Menus: Lulu
  (About, Settings…, Quit), File (sessions, the next and previous recent
  session, Back and Forward, projects, Add files or photos, Archive session, Close), View (the
  palette, the sidebar, the review pane, the Terminal, the Trace view, commit, the sidebar's views By project, By time and
  Archived, the mode) and Help. There is no Commands menu: it repeated the
  palette's list, so the commands live in the palette and Help alone.
- **The composer's `+`**, the one visible entry point: its Add menu's
  Slash commands shows the `/` list (§9.13), which lists every command
  with its key beside its name and puts the one chosen in the text.
- **No key on a control.** A button, a field, a tooltip, a dialog, a menu
  row and an empty state say what they do, never which key does it: the
  search field has no `⇧⌘F`, the corner's tooltips are `Settings` and
  `Help`, the pane has buttons where it had a row of keys. The keys are told
  in three places only: the menu bar, the palette and Help.

The keymap is one table (`keymap::BINDINGS`: context, key, what it does,
the chords GPUI listens for, the command it duplicates). `keymap::bind`
hands GPUI its chords, the menu bar and Help's Keys section read it, a
and a command's key in the palette and in
Help is `keymap::command_key`; a test walks the table and finds every
binding in the menu bar or in Help. Keys a widget handles itself (`enter`,
`y a n`, `@`) are rows with no chord. The commands with a key are `/mode`
(`⇧⇥`), `/settings` (`⌘,`), `/keys` (`?`) and `/exit` (`⌘Q`); `/model` opens the
tray's popover (the first design drew `⌘,` beside it, a slip: `⌘,` is Settings).

Keys stay on screen only where they are the action list of a thing in
front of you: the question card's choices with their letters, a popover's
and the pane's footer rows.

**The mouse** does what a key does: clicking a row opens it in the pane; a
folded work opens in place; a path opens the file in the pane (§14), whose head opens
it in the editor you chose (§7, Settings › Editor); a choice answers; a fact opens its popover; a queued
message's icons edit or remove it. Hover is `raised` and shows a row's
actions (open in editor, copy); every one of them has a key too.

**The system**: a turn that finishes or a question that waits while the
window is not in front posts a notification with the session's name and,
for a question, its title and Allow once / Deny; the dock badge counts
sessions waiting on you. Window size, the pane's width and the sidebar's
state, which projects are collapsed among it, are kept between launches, and so are whether the pane was open and on
which tab (of the session in front when the app was left; it comes back on the
first session of the next launch). Sound is off
by default.

## 7. Layout

```
┌ sidebar ──────┬ centre ─────────────────────────────────┬ review pane ─────┐
│ ● ● ●  ▯ ‹ ›  │ title ▾ folder ⎇ branch  +14 −3  ⊕ ⚙ ? ▯ │                  │
│ Search        │              ╭ map the shell card code ╮   │ Steps 5 Changes 2│
│ Needs you  1  │ ▸ 3 steps · +4 −2 · 8.1s                 │ ───────────────  │
│ ⊘ waiting·coco│ The card lives in tui/shell.rs. …        │ M tui/shell.rs   │
│ LULU… main  + │                    ╭ your message ╮      │ M tui/tests.rs   │
│ current     ⎇ │   ✓ Read 3 files ▸               31ms    │ ───────────────  │
│   yesterday   │   ✓ Edit shell.rs  +1 −1         12ms    │ the diff         │
│ COCO… bridge  │   ⊙ Run cargo test …        running 14s  │                  │
│ ⊘ waiting     │ live: ⠋ Running 14s · 3.1k              │ Open · Revert    │
│ older session │   ↳ queued  ✎ ×                          │        [Commit…] │
│ ▸ 4 more      │ ┌ composer ──────────────────────────┐   │                  │
│               │ │ [thumb] [thumb]                    │   │                  │
│               │ │ ❯ Ask Lulu anything, or drop files │   │                  │
│               │ │────────────────────────────────────│   │                  │
│               │ │ ● Manual  provider ⌄ │ model ⌄  ◎ Low  ▰▰▰ 42% · ⌘K│      │
│               │ └────────────────────────────────────┘   │                  │
└───────────────┴──────────────────────────────────────────┴──────────────────┘
```

- **Overlays.** `/status`, `/clear`'s ask, the `@`
  picker, the command palette, the commit dialog, the recent sessions chooser
  and the Close ask are drawn by one shell (§9.12; the tray's own choices are
  menus over their facts, not overlays): a scrim over the **whole window**,
  the sidebar and the strip too, and a panel on it, centred in the window both
  ways, as a system dialog is; the palette is centred at its tallest and keeps
  its top as its list shrinks (§9.13). One at a time: opening
  one closes the others. The window is the room, so a panel is never taller
  than it less a 24 px margin and its list scrolls inside it. The first design
  centred them on the project (the conversation and the pane beside it,
  under the strip), which put them right of the window's middle by half the
  sidebar.
- **No header, a strip.** The sidebar runs to the window's top edge and holds
  the window controls, as Finder and the Claude app do. Over the centre column
  runs a **strip**, 34 px (the sidebar's title row: `TITLE_BAR_HEIGHT`), with a
  `line` rule along its bottom edge, so the two read as one bar across the
  window; the transcript, the empty session, the pane and the composer start
  under it, and nothing scrolls behind its buttons (#519). Over the welcome
  (§9.16) it is on `sunk`, the sidebar's colour and the welcome's ground, so the
  window reads as one surface. It says where you
  are and acts on it (#521): at the left the **session's title** with a chevron
  (the name its sidebar row shows; a click opens the session's menu, the row's
  `…` menu hung from the title: Rename, Pin or Unpin, Copy session id, Archive, Close,
  Delete…, about the session itself; Rename edits the title there, in the strip, since the row may be
  hidden; Reveal folder is the chip's, not here) and, muted, the project's **chip**: its name, then
  `+1 folder` or `+2 folders` in `hint` when the project has sources, then a chevron. A click opens its menu,
  hung from the chip: **Switch project** (the welcome's project list, with Open project… in it,
  §9.16; only while the session has said nothing, since a session cannot change its folders
  once it has started: after its first message the item is shown disabled, with `only before
  the first message` beside it), **Edit project…** (the dialog of §9.20; Create project for a folder no project has) and **Reveal
  folder** (the primary, in the platform's file manager). The strip also shows the project's
  **branch** with the branch icon in `hint`, mono, from the same live
  reading as the sidebar's header (both are left out when the centre column is
  under 640 px, `strip::ROOMY`, so the title keeps its words); at the right, first, the **view switch**
  (§16): two icon buttons, Chat and Trace (`Chrome::ViewChat`, `ViewTrace`),
  the size of the corner's, 4 px apart, no words and no box; the one in use on
  `raised` with its icon in `accent`, the other `hint` (`text` under the
  pointer); its tooltip and its label are its name alone. A
  press on it never drags the window; it shows the session in front's view
  and sets it. **With the pane beside the session** the strip is two headers
  with a 1 px `line` rule between them, the same line as the pane's own edge
  below: the session's, whose right end, at that rule, holds the changes and
  then the view switch (last, against the rule), and the pane's, over the
  pane's width on `sunk`, holding the corner, Expand Side Panel and the
  pane's toggle at its right. Otherwise one bar, in the order below: the
  switch, then, before the pane's toggle, the
  **changes** the session's tools made, `2 files +14 −3` (the io record the
  Changes tab lists, `+` in `ok` and `−` in `err`, hidden when nothing changed;
  a click opens the pane on Changes), then the window's **corner**: Settings (a gear) and Help (a badge with
  a question mark), 4 px apart, and last, 8 px on at the very edge, the pane's toggle,
  since it toggles what is to its right. The corner's buttons are the panel
  toggles' (`sidebar::panel_toggle`): 28 px with a 16 px icon, `hint`, `raised` under the
  pointer, no word, an accessibility label and a tooltip that says what it does
  (`Settings`, `Help`, never its key); a press asks for what
  the key, the menu bar and the palette ask for. They are drawn in every
  state the strip is, the sidebar docked, hidden or closed where it does not
  dock, and they replace
  the sidebar's foot, which cost every window about 130 px of its list
  (`views/strip.rs`).
  The pane's toggle is 28 px with a 16 px icon, `hint`, `raised`
  under the pointer, with a tooltip that says what it does (`Show Side Panel`,
  `Hide Side Panel` while it is open); the pane has no close button of its
  own. While the pane is open, Expand Side Panel (a 28 px icon, `Maximize2`)
  stands before the toggle: it puts the pane in the session's place, the
  transcript and the composer both out of sight, at every width; the button is
  then Show session (`Minimize2`, its name in the tooltip only), which puts the
  session back beside the pane. Hiding the pane leaves the expanded view. With
  the sidebar hidden (`⌘B`), or closed where it does not dock (§7), the strip
  starts after the window controls with the
  sidebar's toggle (`Show sidebar`) and Back and Forward before the title, so
  the folder is never out of sight (built, #458, #517). Apart from its buttons
  the strip is the window's handle: a press and a move drag the window and a
  double click zooms it (`window.titlebar_double_click()` on macOS, which
  follows the system's setting; `zoom_window()` elsewhere), as the sidebar's row
  does; a press on a button is no press on the strip. The title row's buttons
  sit right after the window controls, in this order: the sidebar's toggle
  (`Hide sidebar`), **Back** and **Forward** (`Chrome::HistoryBack` and
  `HistoryForward`, chevrons; 28 px with a 16 px icon, `hint`, 4 px apart;
  `sidebar::title_buttons`). They are in the sidebar's top row, and in the strip,
  in the same place, while the sidebar is hidden or closed where it does not dock (`⌘B` does not
  move them). A button with nowhere to go is `line`, with no
  pointer, no hover and no click, and keeps its tooltip (`Back`, `Forward`,
  never their keys) and its label; a press on it is no drag of the window
  either. The native title bar's drag area may take their clicks on macOS: a
  live check, [backlog](../backlog.md). The buttons press what their keys press.
- **The running line.** Along the strip's bottom rule, over the centre column
  only, runs a line 2 px tall that says what the session in front is doing, for
  a reader who has scrolled up, or is far from the live node in Trace. It is
  drawn over the rule and the row of the strip above it (the last child of the
  column under the strip, so it is painted after the rule), so nothing moves
  when it comes or goes; it takes no press, and it spans the column from the
  sidebar's edge to the pane's (`Workspace::column_width`); where the pane is
  the column (expanded) it spans the pane, and the sidebar
  and a pane beside the column keep their plain rule. It shows under Chat and
  under Trace alike. What it shows is the terminal's progress bar
  ([tui.md](tui.md) §4), state for state, from the same rule
  (`agent::turn::Signaller`, fed with the conversation's activity and its
  clock, so a failure's 5 s count from when it happened, whether the session
  was in front or not):

  | Conversation | The line |
  | --- | --- |
  | A turn runs | A band a third of the column wide that crosses from left to right, one pass in 2.2 s, again and again: `accent` rising from nothing, `glint` at its heart, falling to nothing again |
  | A question waits for you | Full width, `warn`, still |
  | The turn failed | Full width, `err`, for 5 s, then gone |
  | Idle, cancelled, a denied approval | Nothing: the `line` rule |

  The band moves only while the session in front runs a turn and its window is
  the active one, on a clock that moves (§5): in a window behind another, on a
  held clock, and when the system asks for less motion, a running turn is a
  still line instead, full width, `accent` mixed at 45 % onto the strip's
  ground (`bg`), opaque, so it is one colour over the rule and the row above
  it. Its position is a pure
  function of the turn's time (`run_line::band_at`), and it is painted as four
  two-stop gradients (`Tokens::running_band`). The red goes out by one timer
  set for its end, none on a held clock (`views/run_line.rs`).
- **The turn rail.** At the conversation's right edge, in the transcript's
  height, a session of two turns or more has a quiet column of dots,
  one a turn in order from the top (`views/rail.rs`). It is the
  conversation's: the Trace view has its timeline in its place (§16), which
  shows the session by time. The rail never moves anything. It is the dots
  alone, round and on one vertical line in the middle of the rail's hit
  area, centred down the content, and never on a ground: no background and
  no border behind them, at rest or under the pointer. Every dot is one
  size, 6 px across at the default text size and 12 px apart, every size
  from the type and space scales (a dot is always an even number of pixels
  across, so it draws crisp, and the floor below always clears it, so dots
  never touch). The turn at the middle of what is on screen is the current
  one, its dot in `text`; the other turns on screen are `muted`, the rest
  `hint`. A turn that runs is `accent`, one that waits on you `warn`, one that
  failed or ended unfinished `err` (the SDK's `Standing`, from
  `Transcript::turn_summary`); that colour wins over the greys. As
  turns come the spacing tightens to an 8 px floor; past it the rail shows a window of the dots round the current
  turn, which follows it, its open ends fading over three dots to 75 %,
  50 % and 25 % (`Tokens::rail_fade`, stepped, never animated). The rail is
  never taller than forty-one dots at the floor (`rail::WINDOW`, odd so the
  current turn sits in the window's middle): a few turns keep their 12 px,
  more draw closer within that height, and past forty-one the rail is that
  window, however long the session. While the pointer is on the rail the
  window holds still, so the dots do not move under it: a press or a drag
  then reaches the turns the window shows, and moving off the rail lets it
  follow the current turn again. It keeps clear
  of the list's scrollbar and the pane's resize edge (the hit area's right
  edge is the scrollbar's 16 px and 4 px in from the column's), and of a
  control's row at the content's top and foot (12 px, a control's height and
  8 px): the list's `Latest`.
  At rest the part that hears the pointer is 38 px across (a 26 px reach,
  `Metrics::reach`, and 4 px before and 8 px after it), inside the
  transcript's gutter (§15); the gutter and the plane's room are counted from
  that reach and the 32 px the hit area widens to, whatever the dots' sizes.
  Under the pointer the hit area is 48 px across, the 32 px reach and 8 px
  each side, the dots in its middle, so a pointer on the rail is easy to
  keep there; it is never painted, and no dot grows. The dot under the pointer is drawn in `text`
  (a turn with a colour of its own keeps it), so it is clear which one the
  caption is for, and beside it, to its left and level with it, a short
  caption card (the plane's card look, 274 px at the default text size: 21 of the chrome's letters,
  even, or as wide as the room left of the rail when that is narrower, and
  none under half its width): your message, the first line of it, in `text`
  at most two lines and cut with `…` (a turn nobody asked for says `Turn 3`
  in `muted` instead), over a footer in `muted` at the meta size: `3 of 7`
  at the left and, at the right, the turn's facts as its frame says them
  after its number (`1.2s · 19k → 140`, `running` for its time while it
  runs) or, for a turn that failed or waits on you, the SDK's word for it in
  its colour (`failed` in `err`, `waiting on you` in `warn`); it is held
  inside the column and between those rows (a card shorter than the
  tallest it can be stays level with its dot, or holds to the edge it was
  held at, so never below its dot), and takes no pointer. Hover snaps. The current turn's dot never fades.
  A drag that did not begin on the rail (the pane's
  edge) goes on over it as if it were not there, and the rail shows no hover
  for it; a release anywhere ends a drag of the rail, and the rail is at
  rest again whenever it comes back after the pane or the room had the
  column. A press on a dot goes to its
  turn: the list scrolls to the turn's first row, its message; nothing is
  opened. It stops following, and the turn gone to stays the
  current one until the view moves. A drag along the rail, and past it while
  the press is held, shows each turn as it comes under the pointer. A press on
  the rail never moves the window or takes
  the keyboard; it adds no key, and the wheel
  over it still scrolls the list. Which turn is current is read
  from the list's place and the heights it measured, never by measuring a
  row (`TranscriptState::rail_seen`).
- **Sidebar** (260 px, or as dragged, `sunk`, `⌘B` hides it): its right edge
  is a 6 px zone over the rule beside the centre column, under the title row
  so it never takes a press that moves the window; held and dragged, the
  sidebar follows the pointer between 200 and 420 px (`sidebar::WIDTH_RANGE`:
  under 200 px a row keeps too few words of its title, over 420 px the list
  competes with the transcript), never so wide that the transcript has less
  than its 360 px beside an open pane (`pane::TRANSCRIPT_LEAST`, the pane's
  own drag keeps it too): the pane does not move, the transcript gives; a
  pane opened later beside a sidebar widened while it was closed is drawn
  narrower to leave the transcript its 360 px, and keeps its own width for a
  wider window. A double click on the edge puts it back to 260 px (or as near
  as that room allows), and on the pane's edge to 480 px. Hiding the sidebar
  or the window crossing the docking width ends a drag. A drag under 200 px stops there and never hides the sidebar: `⌘B`
  and the toggle do. A floating sidebar has no edge to drag. Then a search field over every
  session's title and transcript, with the **view menu**'s button (a sliders
  icon, 28 px with a 16 px icon, `hint`, `accent` while the column is not
  the projects') at its right, and after it **Open project** (a folder with
  a plus, the corner buttons' 28 px, tooltip `Open project…`): it opens the project dialog (§9.20) in its Open mode, to choose the main folder in, and adds a
  project to this list, so it sits with the list, not in the window's
  corner (the memory capability's search, `SessionMemory::search_transcripts`: no capability named history exists; the palette's Sessions group reads the same);
  then **Needs you**, then **Pinned**, then each open project as a group, a folder icon, its name and branch (the project of the session in front has its folder in `accent` and its name in `text`; the others are `muted`; every heading is in sentence case, never capitals)
  and a new-session button, its sessions under it (or, in the By time view
  below, every project's sessions under the day groups). A project is a
  **project** ([projects.md](projects.md)): its name is the project's, from
  the user's `projects:` (`agent::project::Project::find` on its folder), and
  the folder's own for a folder no project has, so with no `projects:` entry
  nothing changes. Needs you, Pinned and By time name it the same
  way; the strip keeps the folder and the branch is the primary's. The name is
  read when the project is added and each time the lists are read, so a
  saved project renames it. A header's branch gives way, under
  the pointer or with the keyboard on it, to `…` in the same place (nothing is
  drawn over anything): its menu is New session, Reveal folder, Edit
  project… (§9.20) and, after a
  separator, Archive all done and Close project (it asks when a turn runs or a question waits, §13;
  the bare `×` it replaces is gone), on `…` and on a right click, and `⇥` `↑` `↓`
  reach a header as a row, `⌘.` (the context-menu key, `⇧F10`) opening its menu.
  **One list per project, by last activity** (#534): a session is a row and
  its state is on the row; whether an agent is loaded is never shown and never
  sorts. Open and saved sessions are one list, newest activity first, where
  the activity is the newer of when the transcript was saved and when its agent
  last did something (a turn started, a question arrived): a session that runs,
  waits or was just used is on top because it is active, and a session only
  clicked open keeps its place (a click moves no row; sending in it does). No
  day heading is drawn inside a folder (the day groups are the By time view's,
  below). The newest six are shown, then a `▸ N more` row with
  the fold's chevron that lists the rest and says `▾ Show fewer`; the choice
  is not kept between launches (search reaches every session either way). A
  session that comes to the front (a click, the palette, a search hit, a
  notification, Needs you's row) always has its row in sight: if the list's fold hides
  it, the fold opens, and if its project is collapsed, that opens
  (`Shell::switch_to`, as Rename opens them), and the person folds or collapses
  them again if they like. The list runs to the window's bottom edge: the
  sidebar has no foot. Open project, Settings and Help are the window's
  corner (the strip, above); Skills is `/skills` and the palette's (§10).
  Create project is in the File menu and the palette (§10).
  - **Every project collapses** (#549). (The word is the project's: the
    list of sessions *folds*, `▸ N more`; a project *collapses* to its
    header.) A header begins with a folder icon (14 px,
    `muted` as the name, `folder-open` while the project is open and `folder`,
    closed, while it is collapsed). A click on the
    header collapses the project to it, or opens it: its session rows and its
    `▸ N more` row are not drawn, the header keeps its gap, its branch, `…` and
    `+`. The `+` and the `…` are buttons of their own and do not collapse, and
    neither does a `⌘`- or `⇧`-click, which is the selection's; a drag of
    the header, which arranges the projects, collapses nothing. From the keyboard,
    with the header focused, `⏎` and space collapse or open, `←` collapses and `→` opens;
    `↑` `↓` `⇥` go on to the next stop, which is the next header while the
    project is collapsed (the keyboard's order is what is drawn), and `esc`
    clears a selection before it leaves the rows. Needs you still
    mirrors the project's waiting rows (nothing leaves it), and `⌘1…9` counts
    the rows drawn, so a collapsed project has no number. A session that comes
    to the front opens its project (a row of Needs you, `⌘N`, `⌃⇥`, a search
    hit, a new session, Rename), except the first session of a launch, which
    leaves the project as it was kept; archiving or deleting the session in
    front opens only the project the window lands in, never another it passes
    through. Which projects are collapsed is kept:
    `collapsed`, the paths as `workspaces` keeps them, in `app-state.json` (an
    empty list is not written, and one that cannot be read is none: the rest of
    the file is kept), and the next launch draws them collapsed. The By time
    view has no headers and nothing to collapse, so the session in front may be
    in a project that was collapsed before; coming back to By project opens
    that project.
  - **Needs you** (`hint`, 12 px, medium, as every heading, with the count in
    an `accent_soft` pill) is a section above the project groups that lists,
    across every project, the rows whose state is `waiting on you`, `stopped
    early` or `done` (unseen), newest activity first, each naming its project
    in a label of `hint` between its title and its slot (`coco-mcp`). The title,
    which says which session wants you, keeps at least 120 px, and the
    project's name takes what is left, at most 90 px, cut to `…`. A mirrored
    row never
    carries the `accent` bar: it marks the one session in front, in its
    project's row. It **mirrors** them: each row is in
    its project too, collapsed or not, and nothing leaves it. A click opens
    the session and the states clear as they always do (`done` when the session
    is in front with the window in front, `stopped early` with the next turn,
    `waiting on you` with the answer), so the row goes with them; the section is
    not drawn when it is empty. A mirrored row's menu has no
    Rename (the title is edited in the row of its project, which the fold
    or the collapse opens if it hides it); the dock badge is unchanged.
  - **Pinned** (#539) is a section under Needs you and above the project
    groups, in By time too, that lists the pinned sessions of every
    project. The pin is the memory capability's (`SessionMeta::pinned`,
    `sessions.md`), so a pin is the same in every frontend, and a session
    pinned from the app is first in the TUI's `/resume` and in an editor's
    `session/list`. **A pinned session moves there**: its row leaves its
    project's list (and in By time its day group), and the row in Pinned is
    its own, not a mirror. Pinning is a lasting choice of where a session
    lives, and a pin is meant to hold a session still, which a second row
    moving by activity in its project would undo (the first build mirrored
    it, as Needs you does, and was changed on the day of use: Needs you stays
    a mirror because what waits on you passes). The row still names its
    project, which is what the Claude app loses when it detaches a pin from
    its project (Sources, below). A pinned row is drawn as Needs you's rows
    are: its title, its project's name in `hint` 12 px between the title and
    the slot (the title keeps at least 120 px, the name at most 90 px, cut to
    `…`), and the slot; being the session's own row, it carries the `accent`
    bar when the session is in front, Rename is in its menu (and `F2`), and
    `⌘1…9` counts it. The rows are **in pin order**, the order the pins were
    made in, never by activity, so a pin keeps its place while the session
    runs, waits or is used. A pinned session that waits is in Needs you too
    (a mirror of its row in Pinned). A project whose sessions are all
    pinned is its header alone, and its fold counts the others; Archive all
    done still reaches its pinned sessions. Unpinning puts the session back in
    its project's list in its place by activity. A pin past the sidebar's
    fifty rows of its project is read too (`SessionMemory::pinned_sessions`),
    so the section holds every pin. A reading of the sidebar is one
    listing of the store, however many projects it lists (`sessions::lists`),
    grown until each project has its fifty or the store has no more, and one
    read of the pins, since each read brings the store's index up to date.
    The heading, `Pinned` in `hint` 12 px medium after a pin icon, is not
    drawn while nothing is pinned. It **collapses** as a project's header
    does: a click on it, or `⏎` or space
    with the keyboard on it, collapses the section to its heading, which then
    says how many it holds at its right in `hint` (`3`), or opens it; `←`
    collapses, `→` opens, and it has no menu. Whether it is collapsed is kept
    between launches (`pinned_collapsed` in `app-state.json`, written only when
    it is); a pinned session that comes to the front opens it, except the
    first session of a launch, as for a project. **Pin** and **Unpin** are in
    a saved session's row menu after Rename (on the session's row and on its
    mirror in Needs you) and so in the strip's menu, and in the palette for the
    session in front (`Sessions › Pin session`, or `Sessions › Unpin session`
    when it is pinned; none before anything is saved); there is no key. A pin
    is shown at once and the lists are read again after; the notice is the
    SDK's (`agent::sessions::pin`: `Pinned <title>`, `Unpinned <title>`). A
    session in use is pinned as any other (a pin disturbs no turn). Archiving a
    session takes its pin off, and deleting it takes the pin with it; Restore
    does not pin it again. The
    keyboard's order and a `⇧` range follow what is drawn: Needs you's
    mirrors, Pinned's heading and its rows (none while it is collapsed), then
    the projects; `⌘1…9` counts Pinned's rows and the projects', never a
    mirror.
  - **One row.** An open or a saved session is drawn the same: a 3 px bar, its
    title (what it was named, else its first message) and, at the right end, one
    22 px **slot** that holds exactly one thing. It is the icon of a state that
    needs you (§5: the question mark while it waits on you; the triangle after
    it stopped early; the check for `done`, a turn that ended while you were not
    looking: the session in front is never `done`), else the **git icon** of the
    folder the session works in, else nothing. A running session has no icon of
    its own state here: the **light** crosses its title instead (below). A state
    that needs you wins the slot over the git icon, which comes back when the
    state clears. The current session carries the `accent` bar, and the bar is
    clear on the others. No row says a time or a state in words. They are the
    row's **tooltip**, on the whole row, and its value for a screen reader: the
    state's words (`running`, `waiting on you`, `stopped early`, `done`), else
    when it was last used as the memory capability gives it (`3h ago`, and `now`
    for a session not saved yet); then, when the branch of its folder is known,
    ` · ` and the whole branch (a worktree session's is the one read from its
    worktree); then ` · 3 files changed` (`1 file changed`) while something is
    changed and not committed, or ` · 2 commits ahead` (`1 commit ahead`) once
    the folder is clean with commits not pushed: `3h ago · lulu/chips-wrap · 2
    commits ahead`, `running · main · 3 files changed`.
    **The git icon** is the branch icon (§5) in one of three colours by where the
    folder the session works in stands with git. That folder is the session's
    worktree, else its project's, so sessions that share a folder share the
    state. `hint` is clean: nothing changed and nothing ahead. `warn` is any
    file changed and not committed (an untracked file counts). `ahead`, a
    violet, is clean with commits not pushed: commits ahead of the branch's
    upstream, or, for a branch with no upstream, the commits a worktree's
    branch has that its project's branch does not (a worktree's branch is its
    work to ship); the project's own branch with no upstream is ahead of
    nothing. A folder that is not a repository, is gone or is not read yet has
    no icon. It is read offline with the `git` CLI, never on the window's
    thread nor while drawing, and kept fresh as §13 says.
    **The light** is how a running session shows in the sidebar: its title is
    drawn with a window of three letters in `glint` (§5) that moves a letter
    at each 80 ms tick from the first letter to past the last, then rests about
    three seconds and comes round again. A session that waits on you, a title
    being renamed and a held clock show none, and neither does
    a session that is not running; its slot holds the git icon like any other
    row's. A row that is away from its project's header, one of Needs you or of By
    time, also names its project, in `hint` and 12 px between the title and the
    slot. The title, which says which session it is, keeps at least 120 px, and
    the project's name takes what is left, at most 90 px, cut to `…` (a name
    that fits in that room shows whole, and in a 260 px column the room is
    small, so a long name is cut). A test measures that the title is the wider. The
    row is `space::row(size)`, 32 px at the default text size, and never
    changes height at one size. Under the pointer, with the keyboard
    on the row, or with its menu open, the slot's content is **replaced** (not
    covered) by one 22 px icon button in the same box, `…` (More), the one place
    a row's actions are: the menu holds Rename, so there is no pencil. The
    project's name stays where it is. The menu, on
    `…` and on a right click, is a `surface` sheet with a `line` border, 8 px
    radius, 180 px wide at the default text size (219 px on a project
    header's, for `New session in a worktree`; the key is in the bar, Help
    and the palette), its room for words growing with the text so no item
    runs past it, hung from the row's `…` (its right edge on the button's,
    kept there as the text size changes under it, and never closer than 8 px
    to the window's edge; at the pointer for a right click): Rename, Pin (Unpin on a
    pinned session), Reveal folder, Copy session id, Archive (no row names its key: the bar, Help and the palette do), a separator,
    then Close for an open session (it stops the agent; the row stays as a saved
    one) and Delete… in `err`. A session not saved yet has Reveal folder and
    Close only (nothing on disk to archive or pin). `↑` `↓` `⏎` and `esc` work in it; a press
    elsewhere closes it.
  - **From the keyboard.** `⇥` or `↓` from the search field goes to the first
    row; each row is a tab stop; `↑` `↓` and `⇥` `⇧⇥` move along the rows (past the
    last, to the composer; before the first, to the search field); `⏎` or space
    opens the row's session, `F2` renames, `⌘⌫` asks to delete, `⌘.` (also the
    context-menu key and `⇧F10`) opens its menu (on a project's header `⏎`,
    space, `←` and `→` collapse and open it, above), `⇧↓` `⇧↑` and `⌘A` select
    (below), `esc` goes back to the composer; with the menu up, `esc` closes it
    first, and with rows selected it clears them first. Help names each.
  - **Rename** edits the title in the row: it becomes a field with an `accent`
    border, `⏎` saves it through `/title`'s own code (`agent::title::set`),
    `esc` leaves it, and the keyboard goes back to the row. **Delete…** asks
    once on the Close ask's card, centred in the window on a scrim, with the TUI's words,
    `Delete session <id>?` over the title, Delete and Keep, and only its button
    deletes (`⏎`, `esc` and the close keys keep); it is refused with a notice while
    a turn of the session runs or waits (`sessions.md`), and an open session is
    stopped before it is deleted. The refusal, the deletion and every outcome
    line are `agent::sessions::delete`'s, which the TUI calls too. Rename saves
    nothing for a field left as it began, takes the name back for an emptied one
    (`/title --clear`), and works on an open session the list has not read yet.
  - **Archive** (#536) puts a session away: out of every list, kept, found by
    search. It is the memory capability's mark (`SessionMeta::archived`,
    `sessions.md`) and `agent::sessions::archive`'s words and refusal, the
    TUI's `/archive` too. From the row's menu, the strip's menu and `⇧⌘A` (the
    session in front; with nothing saved yet the SDK says to send a message
    first): refused with a notice, `Session <id> is in use; finish or cancel the
    turn first.`, while a turn of it runs or waits, and nothing is closed or
    marked; otherwise an open session is closed first (the Close path, which
    asks nothing of an idle session), its row leaves the column at once, and the
    lists are read again after, so the row does not come back for the moment
    between the read and the mark. The notice is `Archived <title>`. A
    project header's **Archive all done** archives the project's sessions
    that are saved and not running or waiting (`directory::archivable`), every one
    of them: the ones the fold hides and the ones past the sidebar's fifty too,
    read for the ask and again for the answer (`agent::sessions::workspace_sessions_up_to`
    with no limit), after one ask on the Close ask's card that counts
    them: `Archive 12 sessions?` over `They leave the sidebar and stay saved:
    search finds them and Archived brings them back.` (and `1 session in use
    stays.` or `2 sessions in use stay.` when some run), Archive and Keep; only the button archives (`⏎`,
    `esc` and the close keys keep). The sessions are read again when the answer
    comes, the open ones are closed, and when the session in front was one of
    them the window lands on an empty session of the project (the one
    already there, else a new one), as closing the last one does; the notice is
    `Archived 12 sessions`, or the first thing that went wrong. With nothing to
    archive it says `Nothing to archive in <workspace>.` and asks nothing.
  - **Select** (#549) several sessions and act on them together. `⌘`-click on a
    row adds it to the selection or takes it off; `⇧`-click selects from the row
    last clicked (plainly or with `⌘`: the row, not the session) to this one,
    over the rows as drawn, Needs you's mirrors first, then Pinned's rows, a
    mirror and the session's own row each a place of their own. **A `⇧` range replaces the
    previous one** (Finder's rule): the selection is the rows toggled with `⌘`
    plus the range from the row it grows from to here, so `⇧`-click on A to E
    and then on C leaves A to C and whatever was toggled. A plain click opens
    the session as it does and clears the selection. With a row's keys: `⇧↓`
    and `⇧↑` move the keyboard to the next row that can be selected and make the
    range from where it began to there the range, so `⇧↑` after `⇧↓` shrinks
    it; on a row that has said nothing, with nothing to extend, they move the
    keyboard on and select nothing. `⌘A` selects
    every row drawn, `esc` clears the selection when there is one and otherwise
    goes back to the composer (on a header and at the search row's buttons too).
    Only a saved session can be selected: `⌘`-click
    on a row that has said nothing does nothing, and a range skips it. The
    selection is kept by id, so a session in Needs you and in its project is
    selected in both rows; a selected row is `accent_soft` (the row in front
    alone is `raised`), and a selection is never more than the rows drawn: a
    session that is archived or deleted, a fold that hides it, a collapsed
    project, a search and another view take it out. With two or more selected,
    the menu of a selected row (`…`, a right click, `⌘.`) is the selection's:
    `Archive 3 sessions`, `Close 2 sessions` (the open ones, only when one is
    open), a separator and `Delete 3 sessions…` in `err`; a right click on a row
    that is not selected opens that row's own menu and leaves the selection
    alone. **Archive N** asks nothing (Archived brings them back) and is Archive
    all done's own code: the open ones close, a session in use stays and is said
    (`1 session in use stays.`), a worktree nobody else is in and with nothing
    uncommitted is removed and the rest are kept and counted; the notice is
    `Archived 3 sessions`. **Close N** closes the open sessions that are idle,
    through the Close path and without asking, and says how many stay
    (`Closed 2 sessions; 1 session in use stays.`). **Delete N…** asks once on the Close
    ask's card, `Delete 3 sessions?` over the first three titles and `and 2
    more` (and `1 session in use stays.` when one runs, which is left out),
    Delete and Keep; only its button deletes (`⏎`, `esc` and the close keys
    keep); `⌘⌫` on a selected row asks the same. Each deletion is a single
    one's (the agent stopped first, `agent::sessions::delete`), the worktrees as
    Archive all done leaves them, never asked about one by one; the notice is
    `Deleted 3 sessions`, and the worktrees kept are counted. In the Archived
    view the selection is the same (`⌘`-click, `⇧`-click, `⌘A`, `esc`) and its
    menu is `Restore 2 sessions` and `Delete 2 sessions…`; Restore says
    `Restored 2 sessions`. The selection clears when one of these is chosen.
  - **A session in a worktree** (#538). Every session of a project shares its
    working tree and its branch, so two of them edit the same files; a worktree
    gives a session a checkout and a branch of its own. **New session in a
    worktree** (`⌥⌘N`, the project header's menu after New session, File ›,
    and the palette's `Sessions › New session in a worktree`) makes
    `<workspace>/.lulu/worktrees/<name>` on a new branch `lulu/<name>` from the
    project's `HEAD` and starts a session there: its io, shell, branch and
    project config are the worktree's (`Fleet::start` takes the folder). The
    code is `agent::worktree`, which the terminal's `lulu --worktree` calls too
    (`add`, `list`, `remove`, `rename_branch`, and the one rule for leaving:
    `plan`, `discard`, `leave`, `abandon`, `used_elsewhere`, with the words of
    every refusal and outcome); the app runs it off the window's thread.
    `<name>` is a short id of its own (eight characters), and `.lulu/` is
    written once to the repository's `.git/info/exclude`, after the worktree is
    made, when the repository does not ignore it, so the worktrees are never
    untracked files of the project. Outside a repository, without git, or in
    a repository with no commit, the ask is refused with a notice (`A worktree
    needs a git repository; this folder is not in one.`) and nothing is made or
    asked of a model. The worktree is a checkout of the whole repository: for a
    project that is a folder inside one the session starts at the
    repository's root (`docs/backlog.md`). The session is **listed under its
    project**, never as a project of its own (`agent::sessions::same_directory`
    folds a `cwd` under `<workspace>/.lulu/worktrees/`; `⌘O` stays a folder you
    chose), with the git icon of its own folder in its slot and its branch in
    its tooltip (above); the strip's
    branch is the session's (`Shell::front_branch`) and the project header's
    stays the folder's. The branch of an open session and of each saved row is
    read from its worktree off the window's thread every few seconds and after
    a title. **Titling renames the branch**: `agent::title::set` (Rename,
    `/title`) renames `lulu/<name>` to `lulu/<title-slug>` (letters, digits and
    `-`, 40 at most) while the branch is one lulu made, has no commit of its own
    and is not pushed, with no model call and no word said when it may not.
  - **Leaving a worktree** is `agent::worktree`'s one rule, which the app and
    the terminal's and the editor server's `/resume` delete follow. **The
    worktree is the unit, not the session**: another session in it, saved and
    not archived
    (`used_elsewhere`, asked of the memory capability, not of the sidebar's
    fifty rows) or open in the window (`Shell::open_trees`, saved or not: after
    `/clear` the agent is still in it), keeps it where it is whatever it holds,
    nothing is asked, and the notice says so (`The worktree stays: another
    session still works in it.`). Otherwise, archiving or deleting a session
    removes a worktree with nothing in it uncommitted without a word, a gone
    folder has git's record pruned, and one with files not committed asks once
    on the Close ask's card, `Remove the worktree of “<title>”?` over
    `Uncommitted: a.rs, b.rs and 3 more. Remove deletes them; the branch is
    kept.`, Remove and Keep the files, and only its buttons answer (`⏎`, `esc`
    and the close keys keep the files); the session is archived or deleted
    either way. Deleting asks the TUI's question first. "Uncommitted" is
    what `git status --porcelain --untracked-files=all --ignore-submodules=none`
    says, whatever the person's git config does about untracked files; files
    git ignores (`.env`, a local database, build output) are not in it and go
    with the folder, which is the rule: the branch keeps what was committed.
    The branch is kept in every case, with every commit on it, which is why a
    clean worktree needs no question. **Archive all done** asks nothing of each
    worktree: it removes the clean ones nobody else is in and keeps the rest,
    and its notice counts them (`1 worktree with uncommitted files kept`, `2
    worktrees kept: other sessions work in them`). A typed `/archive` in the
    app keeps the worktree, since the agent stays in it. **A session closed
    with nothing saved** (`⌘W` on the empty session `⌥⌘N` made, closing its
    project, quitting, or an agent that did not start) leaves its worktree
    nobody's: a clean one is removed with its branch (`abandon`: `git branch
    -d`, which refuses a branch with a commit), one the person put a file in is
    kept and counted. Closing a session that saved something leaves the
    worktree alone. The terminal's `lulu --worktree` does the same when it ends
    with nothing saved. A saved session whose worktree folder is gone says so in a
    notice when it is opened (`The worktree of this session is gone (<folder>);
    it runs in the project's folder.`) and runs in the project's folder. A
    worktree is a folder of its own to the fleet (its own MCP and plugins
    capabilities, its project config read from it) and is forgotten with its
    last agent.
  - **The view menu, By time and the Archived view.** The button at the search
    row's right opens a menu hung from it (the View menu of the bar and the
    palette's Settings group, `Sidebar › By time` and `Sidebar › Archived`, ask
    for the same): **By project** (the column as above), **By time**, a
    separator, **Archived** (a check marks the one in use). One axis at a time,
    never both.
  - **By time** (#537) lists the same rows under the day groups of
    `sessions::Age` (Today, Yesterday, Last 7 days, Older, by calendar day in
    the person's zone; a group with nothing in it is not drawn) across every
    open project, newest activity first (`directory::by_time`). A row is in
    the day its last activity (the newer of its save and its agent's last event)
    falls in as of now, by calendar day in the person's zone (`Age::of`, worked
    out each time the column is drawn): a question that has waited since 23:50
    is yesterday's at 00:10, and an open session not saved yet, whose time is
    ahead of now, is today's. There are no project headers: each row names its
    project in the label of a row away from its header (`lulu-coding-agent`:
    the title keeps at least 120 px and the name takes what is left, at most
    90 px, cut to `…`), since the project is the one thing the row
    says that its day group does not; the time or the state is the row's
    tooltip, as everywhere. A `+` sits on the search
    row, after the field and before the view button, and starts a
    session in the project of the one in front (`⌘N`'s: the empty session
    already there outside a worktree, else a new one; with none in front the first project's,
    and its label, `New session in <workspace>`, names the folder it will use,
    or `Open a workspace` when none is open); like the view
    button it is a stop of the keyboard (`⇥` from the search field lands on it
    first, then the view button, then the rows). Needs you stays on top and
    stays a mirror: its rows are in their day group too. The fold is per day
    group: the newest six, then `▸ N more` (`▾ Show fewer`), not kept between
    launches; a session that comes to the front opens the group that hides it.
    Pinned sits under Needs you here too, in pin order, and a pinned session
    is in no day group: its row is in Pinned.
    By time has no headers, so it has nothing to collapse either; coming back
    to By project opens the project of the session in front, if it was
    collapsed, so its row is in sight.
    The row is the projects' row (title, project, slot or `…`, the same
    menu), so Rename, Archive, Close and Delete… work in it. `⌘1…9` counts the
    rows as drawn, Needs you's never. The choice between By project
    and By time is **kept**: `group_by` (`workspace` | `time`) in
    `app-state.json`, read leniently (a value this build does not know is by
    project and costs nothing else; the default is not written). Choosing
    any view (the menu, the bar, the palette) brings the sidebar back if it was
    hidden and leaves the search, whose results would replace the column.
  - **The Archived view** lists the archived
    sessions of the open projects alone (the newest 200 of each, the palette's
    reach; search finds the rest), by time across projects under the
    day groups of `sessions::Age` (Today, Yesterday, Last 7 days, Older; one with
    nothing in it is not drawn), newest first, each row 32 px with its title,
    its project's name (`coco-mcp`, in `hint`: the title keeps at least 120 px
    and the name takes what is left, at most 90 px, cut to `…`) and an empty
    slot at the right end: no icon says a row is archived, since every row of
    the view is, and the time (`2h ago`, or none for a session with no time) is
    the row's tooltip. `← Back to sessions` with `esc` is the first row and
    Needs you is not drawn.
    A row's menu is Restore, Reveal folder, Copy session id, a separator and
    Delete… (it asks, as in the column); under the pointer or with the keyboard
    on it the slot gives way to `…`, whose menu holds Restore (no button of its
    own). Restore puts it back in its
    project's list (`Restored <title>`); a click on the row opens it, which
    restores it too and returns the column to the grouping it came from (by
    project or by time), with the row in sight. `⇥` or `↓` from the search
    field reaches the rows (the way back first), `↑` `↓` move, `esc` on a row
    or the way back goes back (it clears a selection first), `⌘.` opens a row's menu
    and `⌘⌫` asks to delete.
    The Archived view is not kept between launches (it is a place to look, not
    a way of grouping).
    A project's archived sessions are read
    (`agent::sessions::listed`, the one place that tells them apart, so the
    archived do not use up the list's room) only while the Archived view is
    shown: the read costs the store a pass of its own, and nothing else draws
    them. The view button is a stop of the keyboard, before the rows (`⇥` or
    `↓` from the search field lands on it, `⏎` or space opens its menu, `↓` goes
    on to the rows).
  - **Back and Forward walk the sessions that were in front** (`⌘[`, `⌘]`, the
    title row's buttons and the mouse's back and forward buttons). An entry is
    an open session, by the key of its slot (a new empty session is one); the
    window keeps them in the order they were in front, with a cursor
    (`history::History`, `Shell::history`). Back and Forward move the cursor and
    bring that session to the front without writing the history; any other
    session coming to the front goes after the cursor and drops what was ahead,
    as in a browser. A `⌃⇥` cycle records only the session it ends on. Closing,
    archiving or deleting a session takes it out (every one goes through
    `Shell::take_slots`), and neighbours that become the same session are one;
    when the one in front is closed, the session the history then stands on
    comes to the front (else its project's nearest), so what is ahead of it
    is not lost. Per window, in memory, at most 100 entries. Settings and Help
    are not entries (a sheet, with its own keys: Back and Forward are not heard
    under it), nor are the sidebar's view, the review pane or a popover. In the
    composer, and in every text box of the window, `⌘[` and `⌘]` are the window's,
    not the editor's block outdent and indent: a message has no blocks (bound in
    the window's context for every `Input`, `keymap::bind`). The mouse's back and forward buttons and the system's
    three-finger swipe between pages (when the system sends it as a swipe
    event) reach the window as navigation presses and are heard; the two-finger
    trackpad swipe reaches it as a scroll and is not.
  - **`⌃⇥` and `⌃⇧⇥` cycle the recent sessions** (#537). The window keeps the
    open sessions in the order they were last in front, the one in front first
    (`Shell::recent`, by the key of each session's slot, so a close or a move of
    a project does not disturb it). `⌃⇥` brings the session before this one
    to the front, across projects, and puts up the **chooser**: the overlay
    shell of §9.12, centred in the window, 420 px, a `RECENT SESSIONS`
    heading and one 32 px row for each open session in that order, the shape
    of a sidebar row (the title, which keeps at least 120 px, the project's
    name in `hint` in what is left, and at the right end the slot, with the
    icon of a state that needs you, else the git icon of its folder), the one
    reached `raised` with the `accent` bar. A row's value for a
    screen reader is the state's words and the project after them (`running ·
    coco-mcp`), or the workspace alone while the session is idle. Each press after it, `⌃` still held, goes one further
    along the list as it was when the cycle began (`⌃⇧⇥` the other way, and a
    first `⌃⇧⇥` reaches the session least recently in front); the list is not
    rewritten on the way, so passing through a session does not reorder
    anything. A session closed meanwhile leaves the list and the chooser and the
    mark stays on the session it was on. Letting `⌃` go ends it: the chooser is gone and the session
    reached is the one last in front. gpui does tell the window when a
    modifier is released (`ModifiersChangedEvent`, heard on the window's root),
    so the chooser needs no timer and no second key; the window leaving the
    front ends the cycle as if `⌃` had been let go (a release while the window
    is behind is never heard), and a press on the scrim closes the chooser and
    leaves the session reached in front. With fewer than two sessions open the
    keys do nothing. Help lists both under Sessions, the group of the sidebar's
    keys.
  - **Nothing is arranged by hand but the projects.** A project is dragged
    by its header to another place in the list; the order is the list the
    window keeps (`workspaces` in `app-state.json`). A session is not dragged
    and no order of sessions is kept. `⌘1…9` counts the rows in the order
    drawn (the project groups', or the day groups', the rows the fold shows,
    none of a collapsed project), never Needs you's, which would count them
    twice. Collapsing a project is not arranging it: it is kept as a state of
    the project, not as a place in the list.
  - **No count on a project.** The header carries no unread pill: Needs you
    says which session, not how many turns.
  - **The branch of a worktree.** A linked worktree's `.git` is a file whose
    `gitdir:` line names its own git folder; `capability_workspace_context::
    git_branch` (and `branch_of`, for what is not async) reads it, so the
    header, the TUI's welcome and the request's block name the same branch.
  - **Where it does not dock: it floats.** The sidebar docks beside the session
    while the window holds its width, the transcript's 360 px and the pane's
    320 px (`shell::docks_in(viewport, sidebar)`: 940 px for the default 260 px
    sidebar, more for one dragged wider, so opening the pane never moves the
    sidebar). Narrower, the sidebar is closed and the session has the whole
    width; the strip's left holds the window controls, the sidebar's toggle
    (`Show sidebar`), Back and Forward, as when the sidebar is hidden. The
    toggle or `⌘B` draws the same sidebar, whole (search, views, Needs you,
    Pinned, the projects), over the window's left side with a shadow, at the
    width its edge was dragged to; the session under it does not move or
    narrow. It closes when a session is chosen, on `esc` (a search that holds
    words has the field clear them first), on a press outside it (which
    reaches nothing under it), on its own toggle, and whenever the window
    crosses the docking width either way (`Shell::set_width`). Choosing a
    view (Archived, By time) or `⇧⌘F` where it floats opens it on that view
    (`Shell::show_sidebar`). `⌘1…9` counts the rows as drawn, as everywhere. A
    floating sidebar has no edge to drag.
  - **Search finds the archived.** A result for an archived session ends its
    meta with `· archived` (`coco-mcp · 2h ago · archived`), and opening it
    restores it: the agent's `LoadSession` takes the mark off and the window
    says `Restored <title>`. The palette's Sessions group leaves archived
    sessions out of the list an empty query shows, finds them by a query and
    marks their time `· archived`.
  - **A search match is marked.** In a result's quote the words that matched
    are on `accent_soft`: the range the memory capability's search found
    (`TranscriptHit::matched`, from `quote_around`, the one matcher), never
    searched for again in the app.
- **Centre**: the transcript (§9.4), the live area, the composer with its
  attachments, its text and its tray, the composer at the bottom of the
  column in every state but the empty session, whose welcome (§9.16) has it
  in the middle of the column under a setup row, in a block 760 px wide. The
  transcript, the live area and the composer share one measure: 760 px at
  most (`views::MEASURE`, the welcome's block, so the composer keeps its width
  when the first message is sent), centred in the column. In a column
  narrower than 760 px and its two margins nothing is capped: the composer's
  side margin (16 px, `COLUMN_MARGIN`) in from the column's left edge, as
  before. The same holds under the Trace view (§16): the plane takes the
  whole column, but the composer under it is capped at 760 px and centred in
  the column, as under the transcript, so the box does not change width when
  the view is switched. The message's bubble, the work row, the answer, the steps, the
  live area and the composer's box start on the same line
  (`views::column_side`), at every window width. The live area and the
  composer's box end on the same line too; the transcript's rows end at the
  same place, or earlier, at the turn rail's gutter (66 px from the column's
  right edge at the default text size, more with the text:
  `rail::Metrics::gutter`) where the centred column leaves less room than
  that, so no dot of the rail lands on their words. The rail itself stays at
  the list's right edge, by the scrollbar, not at the column's. A test
  measures all of them at 1100 and at 1800 px.
- **The tray** (§9.1): inside the composer's box under the text and a
  `line` rule: on the left the facts of the TUI's status row (the mode's
  icon and word in its token; the **provider** and the **model**, each with
  the fold's down chevron that marks a menu and a 1 px × 16 px `hint` rule
  between them, the provider being what separates the model from the
  mode; the reasoning in one or two words, `Low`, `Off`, `On`
  (`agent::reasoning_brief_shown`), behind the brain icon, with the TUI's
  sentence, `Thinking: on · Effort: low`, as its tooltip; the profile
  behind the Profiles section's person icon, `user-round`, with what it
  reads as its tooltip, `Profile · Reads AGENTS.md and the skills in …`), with
  no `·` between them, and on the right the meter, a pill of the ring (§5) and
  its figure (`warn` past the proactive threshold), `raised` under the pointer
  and while its card is open. A press on the meter opens its
  card (§9.19). A provider
  that does not work is drawn in `err` with the alert icon (`Glyph::Faulty`,
  a circled `!`) after its name, its tooltip the reason: what the config
  alone says (`agent::model_ops::provider_problem`: no protocol, or the
  official cloud with no key to send, a key not used among the reasons), or
  what its model list said the last time one was read
  (`ModelListState::problem`: the server did not answer, refused the key).
  A list is read when the provider or model menu opens, and once, unbidden,
  for the provider in use when a window starts, swaps its model or reloads
  its config, if that provider has an address of its own (a local server,
  most often; an official cloud is not asked until a menu lists it).
  Every fact is live and
  opens a menu over itself (§9.12): the mode a three-row choice, the
  provider its providers, the model the switcher of that provider's models,
  the reasoning its levels, the profile its list; the meter is the one fact
  that opens no menu (above). A choice in the mode, model,
  reasoning or profile menu, and `⇧⇥` on the mode, applies to the session
  at once and is saved as the default, so a new session starts with it; every
  running agent is handed the new config, and a session that never chose
  that setting keeps what it runs at (`SessionSettingKept`). Compact widths drop
  the profile, then shorten the model to its short name
  (`agent::present::short_model_name`, the TUI's too). The provider's fact
  is 140 px wide at most and the model's 220 px, the chevron (and the alert)
  included (`tray::PROVIDER_WIDEST`, `tray::MODEL_WIDEST`: some eighteen and
  thirty characters at the default size, so the facts fit the 760 px measure
  with the profile): a longer name is cut with an ellipsis before its
  chevron, which is never cut, and the model's tooltip is its whole id
  (`unsloth/Qwen4-35B-A3B-GGUF:UD-Q4_K_M`), the provider's its name, or why
  it does not work (above). In a row still too narrow for every fact the
  model gives way faster than the provider (flex shrink, four to one,
  scaled by width), each down to its icons after the ellipsis and a letter
  (`tray::least`); the mode, the reasoning, the profile and the meter keep
  their widths, so at the default size they keep their words. The transient
  words (`press esc again to clear`, which `agent::present` holds for the
  TUI's status row as well, and `enter queues
  while the turn runs`) take the tray's left side for the moment they
  apply.
- **Review pane** (480 px, or as dragged, `sunk`, `⇧⌘O`, or a click on any row): four
  tabs, Steps, Changes, Files and Terminal (§14), the counts beside the first three (the strip's
  Hide Side Panel closes it); the tabs share the row, and where they are wider than the pane
  they give up one thing at a time (`Strip::of`, from the labels measured in the
  strong weight, so a tab made active moves no other, and the pane's width, never
  from a guess): first the counts (the tab keeps its count as its accessible
  value), then the spacing (8 px in from the words instead of 12, and no gap
  between tabs instead of 2 px), and only then the labels, each cut with an
  ellipsis by flex shrink, so the longest loses the most and the Terminal tab is
  never out of reach. A pane 320 px wide at the largest text size has the four labels whole,
  with no counts and the tight spacing;
  under the Steps tab, between the tabs and the step, a toolbar of 28 px
  icon buttons with 16 px icons (every icon-only button of the window is
  that size at every text size; icons beside text are 14 px), in this order: the search field, always there and drawn as the
  sessions' search is (a search icon and `Search in this step` in a
  bordered box; its place among the matches at its end once it holds words;
  `/` puts the keyboard in it, `esc` clears it), Copy this step, Previous step and Next step (`Back to steps` over an
  image); under Changes its toolbar holds the filter of the files (drawn as the
  sessions' search: `Filter files`, every word somewhere in the path, case
  apart, `2 of 5` at its end while it holds words, `/` and `esc` as on Steps),
  then Revert all… and Commit N files…, which act on every file, filtered out
  or not; no
  row of keys is drawn. Its width, whether it is open and its tab are kept
  between launches (`app-state.json`); it comes back as it was left on the
  first session of the next launch, with the keyboard still in the
  composer.

Widths: the window is 680 px wide at least (and 640 high): the transcript's
360 px (`pane::TRANSCRIPT_LEAST`) and the pane's 320 px (`pane::WIDTH_RANGE.0`).
The sidebar is 260 px or as its edge was dragged (200 to 420 px), or hidden
with `⌘B`, and floats where it does not dock (above). The pane is beside the
session when it is open and not expanded, at every window width
(`Workspace::pane_beside`), as wide as it was dragged, less what the transcript
needs for its 360 px, never under 320; only Expand Side Panel puts it in the
session's place. The tray and the composer measure the centre column, the
window less the docked sidebar and a pane beside it
(`Workspace::column_width`): the tray drops the profile when the column is
under 760 px and shortens the model to its short name under
620 px (`agent::present::short_model_name`: the last path component of its
id, cut at its first `-` or `:`, as the TUI's status row does), so a pane
beside the session can do it in a wide window. At any width the model and
the provider are cut with an ellipsis at their widest, and give way while
the other facts keep their widths (the tray, above).

## 8. Formats and wording

tui.md §8, unchanged: the same formatters, from `agent::present` and the
SDK. A turn's work and its answer are told apart by the SDK too
(`agent::turn::TurnView::work`: everything between your message and the
answer, a thought after the last step included; the answer is what follows
it), and the window draws no summary of a
turn in the list. The answer's first sentence, or the problem's title when it
ended in one (`TurnView::summary`), is the body of the notification a session
out of sight posts when its turn finishes (§6); a session's title is what the
TUI saves.

## 9. Components

Each of tui.md §9's components, what the app draws for it, and the
gpui-component widget behind it (gpui-kit 0.7.3 → gpui-component 0.7.3). Where the column says own, no
gpui-component widget fits and the app draws it from `div`s and tokens.

| § | Component | In the app | Widget |
|---|---|---|---|
| 9.1 | Input | The composer: `surface`, 10 px radius, full width. Attachments as thumbnails on a row above the text (an image shows itself, a long paste its name and size, each with a remove; a press on an image's card opens it whole in a lightbox, an overlay of §9.12, closed by `esc`, the scrim or `⌘W`, with its name, format, size and weight on its title row); then the text, one to eight rows, typed text in its colours, with the `+` at its left and the send button at its right (§5); then the tray (§7). The `+` is a 30 px square icon button (`muted`, `raised` under the pointer and while its menu is open, tooltip `Add files and more` while its menu is closed) that opens the **Add menu** over the box (§9.12): Add files or photos (`⌘U`, beside it), Add folder, Slash commands, Skills `▸` and Plugins `▸`, each of the last two a submenu (below, "The Add menu"). Files and images drop onto it or paste into it. `enter` sends or queues; `⇧enter` a new line. Placeholder `Ask Lulu anything, or drop files here`; disabled under a question with `Answer the question above to continue` | `Editor` (gpui-component's input in editor mode, the only mode that colours ranges; see below) with the TUI's typed-text colouring; the tray's facts are own buttons |
| 9.2 | Hint row | None (§6) | |
| 9.3 | Status line | The tray (§7) | own row in the composer |
| 9.4 | Your message, and the turn | A turn is the unit: your message, its work, its answer and its footer. **Your message** is a bubble at the column's right edge (§15): as wide as its words and no wider than 78% of the column, on `surface`, 12 px round, no bar; it never folds. A message over six lines shows its first five and `… N more lines` in `hint`, a click shows it whole (`Show less` cuts it again); a message that carried images shows a thumbnail each in a row under its words inside the bubble (§15), and a click opens the image whole in the pane (§14). **The work** is everything between your message and the answer: the thoughts, steps and narration, up to the first text with something in it after the turn's last step, so a thought after the last step is work too (`agent::turn::TurnView::work`); the answer is that text and what follows, in full Markdown (§9.8), then the footer, with `N files changed` linking to the Changes tab on the last turn. A finished turn whose work is three rows or more shows its work as one row, the last turn the moment its answer is done: `▸ N steps · +A −D · time` in `muted` (a turn replayed from its record has them as it had them live; a saved turn with no record has no steps, so no work row, and the notice `Saved without a record of the steps: only what you said and what lulu answered.` is said once above each run of such turns, §13); a click opens the work's own rows in place, the same rows the turn showed while it ran, behind a 1 px `line` rule between your message and the answer, the row's `▸` turned `▾`, and another click shuts them. Less than three rows are left as they are, a turn with no step has no work row, and a turn that still runs, or waits on you (a question or an approval card), is not finished: its steps stay in view as they come. A turn that ended in a problem (stopped by you, stopped early, failed, the agent gone) shows your message, its work and the problem block where the answer would be (§9.10), which never folds; its work is open while it is the last turn, so what went wrong can be read from its steps, and folds like any other once the next message begins. A click on the work row of the last turn opens it, and what you opened stays open, through every redraw and once the next turn begins. 28 px of space lies between turns. A click that opens or shuts a row leaves the rows in view where they are, the clicked one with them: a reader at the end is held there, not taken to the new end, and the way back shows | GPUI's `list` over a `ListState` the transcript owns (`views/transcript/scroller.rs`: gpui-kit's `MessageScroller` drawn here, since it cannot hold the reader's place), over own rows |
| 9.5 | Reasoning | `◇ Thought for 3s ▸` in hint; live, `◇ Thinking…` and its last three rows; click opens it in the pane | own row |
| 9.6 | Step | One row: glyph, verb medium, target muted (a path or a command in mono), meta hint. A path in the target is a link to the editor, except on a failed step (the file may not exist), where it is plain mono text; hover shows open-in-editor for a path that is a link and a copy of the target on any row (§15); a running `Run` or `Wait` says `output in the pane`, where its command shows and the lines it has printed so far, then its result once it ends (§14); a `Wait` or a `Stop` names the command of the job it is about, `Wait for just verify` (the words in the UI face, the command in mono as a `Run`'s, cut by width), and the `Run` that sent a command to the background wears a small `background` tag after its command; click opens the step in the pane; three reads fold | own row |
| 9.7 | Edit and diff | A `surface` block with a 1 px `line` border: number, sign, code in syntax colours; row and word tints; hunk headers; folded after 12 rows with the whole in the pane | `SyntaxHighlighter` (tree-sitter) over the diff's lines |
| 9.8 | Assistant text | Markdown in Inter 14 px on a 22 px line (`Body`), in the app's own scale: headings h1 18 px, h2 16 px, h3 and below 14 px, semibold in `text`; a 10 px gap between blocks; inline code on `raised` in `text`, in mono one pixel under the body (13 px); fenced code in `surface` with a 1 px `line` border and syntax colours; links in `accent` (a path that exists is one: the same chip in `accent`, with the library's faint underline); lists, a block quote behind a 2 px `line` bar in `muted`, a rule and a table in `line` under a `hint` header (§15); the footer under it | `TextView::markdown`, styled in `theme::text_view_style` |
| 9.9 | Notice | `→ ` and one line in muted | own row |
| 9.10 | Problem states | A block: glyph and medium title in its colour, the cause, then buttons: Resume / Start over / Try another model…; Try again / Compact the conversation / Cap the context window…; the first is primary. `enter` on an empty composer is still the first button | own block, own button (`cards/button.rs`) |
| 9.11 | Question card | In the live area: `warn` border, title by verb, the mode's reason and `why am I asked?`, the preview (a diff, `$ command in dir`, or one line), the choices as buttons with their letter (a revert's question has two, Allow once and Deny: no rule covers a revert, so it never offers to allow it for the session; neither does a command the gate judged risky, which also shows a `warn` row under the command for each finding, `<reason> · <target>`, the target only where the finding has one). A question in another session shows as a notification with Allow once / Deny / Open session (§13) | own card; the notification is own too (`views/toast.rs`) and, with the window behind, gpui's system one |
| 9.12 | Sheet | Every choice from the tray (the mode, the provider, the model, the effort and thinking, the profile) is a **menu** over its fact, not a centred popover, and so is the composer's Add menu over its `+`: a `surface` sheet with a `line` border, 8 px radius and a shadow, 220 px wide (the provider's 240 px, the Add menu's 260 px, the model's 320 px), its bottom 6 px over the fact and its left edge on the fact's (over the model when the tray shows no reasoning or no provider, over the mode when it drops the profile), no scrim, no title, detail line or keys row; a row is the choice's icon where it has one (the mode's shield or bolt), its name and an `accent` tick on the one in use (the one mark of the row in use in every menu, the sidebar's too: no row is filled), `raised` under the pointer and under the keyboard, what it means is its tooltip, a locked row is `hint` (and left out of the effort menu while another row there can be chosen); a group's name over its rows only where every row has a group, and a rule between groups (no name over a group of one row that repeats it). The **model** menu lists one provider's models, as a plain list: the provider in use's, or the one chosen on the provider menu, which opens it; over the list a search field (a magnifier in `hint`, `Search models` in `hint` until something is typed, a 2 px `accent` caret, a `line` rule under it) takes every letter typed, and the list is what scrolls, never taller than the room above the fact less a 24 px margin. A menu opens above its fact, as the tray is at the bottom of the window; where the composer is not (the welcome's, in the middle of the column, §9.16) and the list whole would be cut above while there is more room below, it drops from under the fact instead (`popover::Side`), and so do its submenu, the `/` and `@` lists (§9.14) and the meter's card, a list never taller than the room on the side it opens on. A filtered list chooses its side once, for the list at its tallest, so it does not change sides as it is typed to. The **project** menu of the welcome's setup row (§9.16) is the same menu hung from the project button: each project open in the sidebar with its branch in `hint` mono on the right and the `accent` tick on the one the session is in, then, under a rule, `Open folder…` with `⌘O`; 300 px. A provider that lists no model has one row instead: its reason, in `err` behind the alert icon when it failed, or `loading models…`, `no models`, with `fix in Providers` as its tooltip, and a press opens Providers on it. The **provider** menu lists every provider by name, one that does not work in `err` with the alert icon after its name and its reason as its tooltip, and, under a rule, `Providers…` behind the gear, which opens that Settings section. It has the keyboard as a popover does; a press outside closes it, and a press on its own fact closes it without opening it again. Two shapes otherwise. A **popover** (`/status`, and `/clear` while a turn runs): 540 px, `surface`, `hint` border, an **overlay**: centred in the window, both ways, on a scrim (`scrim`) over all of it, the sidebar and the strip too (it is drawn deferred, anchored at the window's corner, so it covers the window whichever view draws it), never taller than the window less a 24 px margin, so its list is what scrolls and it cannot leave the window at any size; a press on the scrim closes it and is not passed to what is under it (the tray's facts and the meter under it cannot be pressed while it is open). Every overlay, the palette, the image lightbox, the commit dialog, the recent sessions chooser and the Close ask too, is this one shell (`popover::overlay`, with a placement: centred, or centred at a fixed tallest height so its top stays put) and shows one at a time; a title row with its scope; rows in groups; a detail line (the focused row's, else the sheet's note, as the TUI's: `/status` the Warnings note); a keys row (the image lightbox has none: `esc` is its one key).
 A **sheet** for Settings and Help (§10), on the same overlay (`popover::Place::Margin`) drawn by `Shell` (`views/shell/sheet.rs`): centred in the window, 1040 × 720 at most and never nearer than 40 px to its edges, and under 760 px of window width it fills the window with no margin and no rounding; 10 px radius, `surface`, a `line` border and the popovers' shadow; sections on the left (220 px, both pages) under a search field (§10), each with its icon (§5: 14 px, before its name, in the row's text colour), content on the right, no title bar, a 24 px close `×` at the page's top right (the panel toggles' button, `sidebar::corner_button`, tooltip `Close`), fields that save as you leave them. One sheet at a time: Settings asked for while Help is up replaces it, and the other way round; asked for again, it shows the section asked for. Overlays show one at a time too, so opening a sheet (the one place `Shell` makes it, whoever asked: `⌘,`, the menu bar, the palette, a link) first closes what else is up, as `esc` would: the session's palette, the composer's `/` list (its text kept), tray popover, meter card, image lightbox, `@` list (its text kept) and the pane's commit dialog or question, and the shell's own, a row's menu, the `⌃⇥` chooser, a title being renamed, and a Close ask, which is kept, as `esc` keeps it. Nothing is left drawn behind the scrim, and when the sheet closes the keyboard is in the composer. It closes on `esc` (after the search field's text, then what is open in it, §6), `⌘W`, the `×` and a press on the scrim, a field in hand being saved or refused as leaving it does (a settings sheet saves as it goes, so a press on the scrim loses nothing). It is modal: it is drawn beside the window's root, outside the key context the conversation's chords are bound in, so `⌘N`, `⌘O`, `⌘1…9`, `⌘K` and `⌘B` are not heard while it is up, and `⌘,`, `⌘W`, `esc`, `⌘Q` and the menu bar's Settings, Help and About are; `⌘Q` goes through the session in front, which guards a revert or a commit queued for the end of the turn (the first `⌘Q` with one queued closes the sheet, so that the guard's notice is seen, and the second quits); a turn goes on underneath, and a question that arrives does not take the keyboard from it, with the review pane open too (the pane gives way without moving the keyboard; the window tells the session, `Workspace::surface_open`, as it does for the palette, and `esc` that did reach the conversation under a sheet denies nothing: the ladder counts the sheet as a surface), while the sidebar's row and the system notification still say it. `⌘,`, the menu bar and the other openers find the one main window (closing it quits the app), bring it forward and open the sheet on it. Choice, toggle, value, link, action and locked rows as in the TUI; a toggle is a switch on its row's right with no word (the Settings pages' rows, §9 "The Settings sheet") | own popover shell (`views/popover.rs`) over a `popover::Sheet` model; Settings and Help are pages of that sheet with their own sections and controls (`views/settings/kit.rs`) and gpui-component's `Switch` and `Input` |
| 9.13 | Palette | The overlay of §9.12 on its scrim, 640 px, centred in the window at its tallest (at the default text size: a 36 px filter row, the 430 px list, a 40 px keys row; `palette::tallest(size)`), and its top stays there as the list shrinks while you type, so the filter never moves (the first design put it 120 px from the top); filter, groups (Commands, Settings, Skills, Sessions across every project, matching titles and transcript text), rows; a command's key beside its name as a bordered `kbd`, the alias at the end of its description; a keys row, read from the keymap's Palette rows. `⌘K` opens it, on every group. Commands are picked into the text by the `/` list (below), not by the palette: `/` in the composer and the Add menu's Slash commands both show that list. Matching is the TUI's (`agent::commands::fuzzy`: starts with, holds, letters apart, then an alias, a value, a word of a description under `⌘K`; the typed letters, the slash included, in `accent`; a name typed whole takes the focus), so with `mo` `/mode` comes before `/model` (the table is alphabetical) and `/status` follows, whose description names a model. Sessions: the 200 newest of every project are listed (read again each time the palette opens and when a session is saved), matched by title with the same rules; a hit in a transcript comes from the memory capability's search (`SessionMemory::search_transcripts`, run 150 ms after the typing pauses, so what was just said is found) and quotes the words around it; five sessions when the filter is empty, eight when it is not. `enter` runs, opens or loads, `tab` completes a command or skill into the composer, `esc` clears the filter and then closes. `tab` puts the command at the start of the text, before what is written (in place of a word a leading slash starts), the caret after it. **The `/` list** (`views/slash_menu.rs`), the one way to pick a command into the text: a `/` typed at the start of the composer, or the Add menu's Slash commands (which writes the `/` at the start, before what is written with a space, the caret after it), and while the caret is in the word after that leading slash (`agent::commands::verb_at`: up to the first whitespace, so `/as why` lists `/aside` with the caret after `as`) a list shows over the composer's top edge, 6 px above it, as wide as the box up to 560 px and 320 px tall at most before it scrolls: the commands and skills the word matches, ranked as the palette ranks them (`palette::matching` in `Scope::Commands`), each row the name with the typed letters in `accent`, what it does in `muted` on one line, and on the right `Skill` or a command's key. It has no filter of its own: the composer's text is the filter and keeps the keyboard. `↑↓` move round the ends, `enter`, `⇥` or a press puts the focused one in place of the word as `/model ` with its space, what followed kept and the caret after the command, and runs nothing; `enter` again sends the line. It follows the caret, which may move without an edit, and goes when the caret leaves the word. `esc` hides it until the next edit, and `⌘W` closes it before the session; nothing matching hides it; a line put in by code (a recalled message) does not show it; a sheet opening closes it, the text kept. A command line sent from the composer (`enter` on text that starts with `/` and a verb) is never chat: a builtin goes to the window (`Workspace::run`), any other verb, a skill, to the agent as `AgentOp::Slash` (its outcome is a notice or a prompt that starts a turn); a skill chosen with `enter` in `⌘K` goes into the composer. A session chosen opens in the window (`Shell::open_session`); a setting opens the Settings sheet where it shows it: the rows are `Section › Row` over §10's fifteen sections, named by `sections::Section`, the one list the window's navigation reads too. With an empty filter the Settings group lists one headline row for each section (with the value the tray holds, where it holds one); with text in it the group also finds every other row the sheet's index holds (§10: `views/settings/index.rs`, the one source the sheet's search reads too), by a query of three characters or more that starts a word of the row's own name, after the `Section › ` (or by the row's whole name, however short: a server called `gh`) (`Entry::tail`: never by letters apart, never by the section's name, so `e` or `pr` lists none of it and Sessions stay in view), and `enter` goes to that row as the sheet's own search does; only rows the sheet can land on now are listed (§10). The filter is the first and largest thing in it: a search icon in `hint`, the typed text at 15 px (`Slot::Filter`, the Files dialog's too) and a placeholder in `hint`, not the first design's `⌘K` label | `Command` (`filterable(false)`, `searchable(false)`, the TUI's rules) under a header of its own: an `Input` at `Slot::Filter`, because `Command` fixes the size of the field it draws itself; a bordered key cap of its own (`views/keycap.rs`) |
| 9.14 | `@` list | The list of §9.13's `/` list (`views/composer_list.rs`), over the composer's top edge, 6 px above it (under its bottom edge where the composer is in the middle of the column and the room is below), as wide as the box up to 560 px and 320 px tall at most (less in a short window, 8 px from its edge) before it scrolls; it has no filter, title or footer of its own: the text keeps the keyboard and is the filter. It shows while the caret is in a mention, an `@` that starts a word (the start of the text or after whitespace: `me@home` is an address) up to the caret, whatever put the caret there (typing, a press, an arrow, a recalled message), while nothing else is over the composer and no question waits, and lists what follows the `@` (`agent::file_picker::Picker` driven inline, `follow` on every edit and every frame, the terminal's state and rules): the top level with nothing typed, folders first; a folder's contents after `dir/`; else the names that start with it, hold it or have its letters apart, best first, 20 at most. A mention just started reads the project again off the window's thread (`workspace_fs::walk_nofollow`, six folders deep, 5,000 entries, hidden files, build folders and the repository's own nested linked worktrees left out), so a file made a moment ago is found. Each row is a folder's or a file's icon in `hint`, then the path in mono at the body size, the folder it sits in `muted` and the part the mention matched in `accent` bold; the focused row in `raised`. `↑↓` move (stopping at the ends), `enter` or a press writes the focused row in place of the mention up to the caret as `@path` and a space, the text after the caret kept and the caret after the space, so the list goes; `⇥` writes it without the space, the caret against it; a folder is written `@dir/` either way and the list goes on inside it. A path's spaces, backslashes and a leading `~` are written escaped as a dropped file's are (`agent::file_picker::mention`), so the model reads the file and the composer colours it whole. `esc` hides the list until the text changes (the ladder's first rung, `agent::ladder`'s surface, above a running turn's stop), and `⌘W` closes it before the session. A popover, the palette, the meter's card, the lightbox or a question coming up takes it away; a sheet opening closes it, the text kept. Help lists its keys under File picker | `views::files` (the rows and the keys) and `views::composer_list` (the panel), over `agent::file_picker::Picker` (`follow`, `rows`, `move_focus`, `choose`, `close`), which the terminal drives the same way, its goldens unchanged |
| 9.15 | Detail view | The review pane's Steps tab (§14) | own panel (§14 says why not `Dock`) |
| 9.16 | Welcome | None. An empty session is drawn as the welcome: the centre column holds one block, 760 px wide at most and a little above the middle of the column, with, from the top, lulu's **mark** (§4; the outlined look, 56 px wide and 44 px high, centred, 16 px above the setup row, on the welcome's ground; the composer stays where it was without it, since the block's room under it grows by the mark's height and its gap, and the neurons' quiet middle reaches up over it too), a **setup row**, the composer with its tray (the same `composer::render`, so its editor, focus, text, history and attachments are the ones it has at the bottom; its text wraps at the block's width, which is the measure of a transcript's column too, `views::MEASURE`) and under it the **chip**. Every other state has the layout of §7 (the transcript over the composer at the bottom), and the first message goes from the welcome to it: the setup row and the chip go, and the composer comes down to the bottom at the same width: the measure, 760 px, centred. The pane beside does not end it: the welcome keeps the column left of the pane, its block in the middle of that column and the neurons under that column only; the pane expanded takes the column, the welcome with it, and closed or put back beside, the welcome is there again. The setup row (`views/setup.rs`) is 13 px `muted` text, its controls 28 px tall and 4 px in from the box's edges: at the left the **project** button (the open folder icon in `accent`, the project's name medium in `text`, cut with an ellipsis before it pushes the branch or the box out of the row, a chevron in `hint`; a press opens the project menu of §9.12, listing every project open in the sidebar with its branch and, under a rule, `Open folder…` with `⌘O`, which does what `⌘O` does; choosing another project, a row addressed by its folder and not by its place in the list, replaces the empty session with a session of that project (`Shell::begin_session` with a carry: it reuses an empty session already there that is not in a worktree and has nothing written in its composer, else starts an agent), which takes what the composer holds, its text and its images and long pastes under the chips they had, and closes the empty one left behind, so the sidebar keeps no stray `New session`), then the session's **branch** (the git branch icon and its name in mono, read only: its worktree's, else the project's) and, at the right end, the **Worktree** box (16 px, a `hint` outline, filled `accent` with a tick when ticked, with its label in one 28 px hit area). The box always shows the truth: it is ticked while the session is in a worktree of its project. Ticking it starts a session in a worktree of its own (`Shell::begin_tree_session` with a carry, as `⌥⌘N` starts one), which takes what the composer holds and closes the plain empty one; unticking is `begin_session` in the project with a carry, and closes the empty worktree one; closing an empty session in a worktree leaves its clean worktree nobody's, so it is removed with its branch (`abandon_all`, §7). What goes along is read from the empty session when the new one is there, not when the move was asked for, so what is typed while it starts goes too, with the caret at the end of the text; a session that has said something since is left as it is, nothing is taken from it and it keeps the front, and the new session stays empty beside it. One move of a session is on its way at a time: while it is, the row is busy (the project button and the box in `hint`, no press) and a second move of that session asked of the window is ignored; a start already on its way for the same place (`⌘N` there) takes the first carry asked for. In a folder that is not a repository the box is disabled (`hint`, no press, the words of the `⌥⌘N` refusal as its tooltip). The window knows the projects and the branch, not the session: it hands them down as a `Setup` when they change (`Shell::setup`, before the session draws, as the sidebar's width is), and a choice is asked of the window once the session's update is over. The chip is the one thing the project suggests, with no group label, centred under the composer: a review of the files the last session changed (from the io capability's record), only when it changed some; otherwise there is none, and the welcome is the setup row and the composer alone. It is as wide as its words, on `surface` with a `line` border and `raised` under the pointer, an `accent` arrow at its left; one click sends it. It is on the keyboard too: `tab` in the composer of an empty session goes to it (it has a `hint` border while it holds the keys, as any focused box), `enter` runs it and `esc` or `tab` returns to the composer (the window's tab stop is taken away on the chip, `keymap::bind`); Help lists it under Composer. The welcome's ground is `sunk`, the sidebar's colour, and the strip over it is `sunk` too, so the window reads as one surface; a session with turns is on `bg` again. Behind the block lies a field of neurons drawn as a ghost (`views::neurons` over `neurons::Field`): cells at three depths, the far ones small and faint, the middle ones and five near ones larger with a membrane and a nucleus, each with tapering, forking dendrites and one or two long, winding axons to a neighbour, all in `muted` mixed into `sunk` (at most 10 %), the middle where the block is quieter still (the ground at 72 % laid softly over it). Every two seconds or so a cell fires: its body glows, a signal runs down its axons to the next cell, which may fire in turn, and out along its dendrites to a flash at their tips, in `accent` with a `glint` heart (`glint` with an `accent` heart in a light set); the lit fibres fade over about three seconds and each depth drifts a few pixels by its own amount. The pointer wakes the cell it passes, and each key typed in the composer lights a cell a little way past one side of its box or the other, at its height. The session draws no ground of its own while empty: the field is its ground, a view of its own mounted cached in the shell under it, which moves thirty frames a second only while the empty session is in front of the active window on a moving clock with no less motion asked for (`App::reduce_motion`), so a frame draws the field and the shell and never the session. The resting cells are built once for a size and a look as solid triangles, with no tessellation, and are a cached view of their own drawn again only when a depth has drifted a quarter pixel; a frame builds only the light. Otherwise the field stands still as it was, or, on a held clock or with less motion from the start, with every sixth cell lit, as the boards show it. The same window size gives the same field; a far or middle cell's place and shape come from its own cell of a grid, so a window that grows keeps them, and the field is built for the size rounded up to 64 px, so a window being resized builds it again only every 64 px and goes on from the old one's time. No version, tagline or path: those are About's (§10); the project is the setup row's and the sidebar's | own |
| 9.17 | Aside | A card in the live area, `line` border, `Aside` and `not saved`, the answer, then Keep in the conversation / Dismiss as buttons | own card |
| 9.18 | Shell card | The same card: the run's row with `open in the pane`, the output's tail, then Save into the conversation (primary) / Skip | own card |
| 9.19 | Context meter card | A press on the meter or `/context` opens it over the meter, its right edge on the meter's, 300 px: a `surface` card with a `line` border, 10 px radius and the menus' shadow. `14% of context used` (the percent strong, the words `muted`) with `~39.1K / 262K` on the right; a 4 px bar on the `raised` track, each part its share of the window in its colour; a row for each part, a 10 px swatch, its name and its count on the right: System prompt (`muted`), Tool definitions (`ahead`), Messages (`tag_path`). Under the parts, a rule and one row, `Context details…` behind the gear (`agent::present::CONTEXT_DETAILS`), `hint` with `raised` under the pointer, the shape of the provider menu's `Providers…` row (§9.12), inset 5 px from the card's sides and foot as a menu item is, its gear in line with the swatches: a press closes the card and opens Settings on the Context page (§10). No title or keys; it never has the keyboard. `esc`, `⌘W`, a press outside it or a second press on the meter closes it | `views::meter`, what it says `meter::Card` |
| 9.20 | Project dialog | An overlay of §9.12, centred, 480 px, that writes the user's record of a project ([projects.md](projects.md)). **Open project** (`⌘O`, the File menu, the sidebar's button, the welcome's `Open project…`, the project chip's Switch project) is the same dialog in its Open mode, titled `Open project` with Open for its button, and it is all that opens: no platform chooser comes up over it, so the way to a project of a main folder and others is in view. Its form is **Main folder** (the folder in mono with `~` for the home, or `No folder chosen` in `hint`, and its **Choose…** button, which says `Change…` once a folder is chosen and replaces the main folder, the project of the new one with it), **Other folders** (one row each with a remove `×`, and **Add folder…**, off until a main folder is chosen) and then **Name**; only the main folder is required, and Open is dimmed and does nothing until it is chosen (`Draft::can_confirm`; `enter` in the name with none says `Choose a folder to open.`). With no folder chosen the keyboard is on Choose…, ringed in `accent`, and `enter` or space asks for the platform's folder chooser; the folder chosen gives the keyboard to the Name, which holds the folder's name selected, where `enter` opens. So the quick path is `⌘O`, `enter`, a folder picked, `enter`. With the dialog already up `⌘O` is Choose…, asking for the main folder's chooser (one at a time). Pick a folder and press Open with nothing else changed and the folder is opened as the implicit project it is, with no write to the config; naming the project or adding a folder writes the record (`Draft::writes_record`) and then opens the main folder. A main folder that already has a record fills the dialog in with it (Edit project's, Open for its button): opened as it is, nothing is written. Otherwise it is titled `Create project` (from the File menu or the palette's `Sessions › Create project`, empty, or from a header whose folder no project has) or `Edit project` (a header's Edit project…, or `Sessions › Edit project` for the project in front, when the record exists). Opening it closes what else is up, a sheet included, as a sheet opening does. A **Name** field (the record's name, or the folder's for a new one; it has the keyboard, `enter` saves; in Open project it comes last, after the folders); then **Folders**, one 30 px row each in mono with `~` for the home, the first marked `primary` in `hint` and each other with a remove `×`; **Add folder…** opens the platform's folder chooser, and with no folder yet it picks the primary (the dialog then becomes that folder's record if it has one); a chooser that answers after its dialog closed adds nothing. Cancel, and Create or Save (primary). A save runs off the window's thread (`Saver::save_project`): it reads the file's `projects:` again through the SDK's loader, since the window does not watch the file and an entry removed by hand must stay removed, applies `agent::project::set` to that list, and writes it through the saver's config writer, as a provider is saved. A refusal is said under the name in `err`, in the SDK's words (`The project is not saved: it has no name.`; a folder not on this machine adds that such an entry can be kept in `config.yaml`), as is a file that could not be written (`agent::present::config_not_saved`), and nothing is written. After a save the projects are named again from the file, a primary not in the sidebar is opened as a project, and, when the folders changed, the session in front says `Saved project "lulu". Its folders apply to new sessions.` (`agent::present`: a running session's folders were fixed when it started; a rename alone says nothing). `esc`, `⌘W`, Cancel and the scrim cancel. No Delete: a record is removed in `config.yaml` ([backlog](../backlog.md)) | `views/shell/project.rs` over `project_dialog::Draft`, which holds the name, the folders and the refusal, with its own tests |

Steps' words, the problem titles, footers and notices are `agent::present`'s;
the app says nothing of its own except its chrome.

### The composer, the tray and the popovers

How they are built, where it differs from the first design, and why:

- **The text is an `Editor`, not a `Textarea`.** gpui-component's textarea
  cannot colour ranges of its text; only the editor mode takes decorations, so
  the composer is an editor with its line numbers, folding, auto-close and
  smart indent off. What each char is comes from `agent::typed` (moved out of
  the TUI, which calls it too); the app only gives each its token. `⇧enter`
  keeps the previous line's indent, an editor habit. Its height is estimated
  from the lines and the width (one to eight rows), not measured.
- **`↑` and `↓`** walk the history only from the first row going up and the
  last going down, or while already walking; the end of the walk is an empty
  composer, as in the TUI.
- **Attachments** are chips in the text as in the TUI (`[Image #N]`, `[Pasted
  text #N · …]`, coloured only while held) and cards on a row above it, each
  with a remove that takes the chip and one adjacent blank out of the text and
  touches nothing else in it. A press on an image's card, not on its remove,
  opens the image whole in a lightbox: an overlay of §9.12, closed by `esc`, a
  press on the scrim or `⌘W`, with its name, format, size and weight on its
  title row. It is one more overlay on the shared shell, and opening it closes
  the others. A dropped or pasted image is an image part when sent, through the
  SDK's one image loader; any other dropped file is an `@path` mention at the
  caret (a space in the path written `\ `, so it is read; `@` opens the file
  dialog, §9.14); a lone path to an image pasted as text is an attachment; a
  long paste (over 3 lines or 800 chars) is held and swapped for its text when
  sent. A message with an image is always a turn for the model, even if it
  starts with a `/command`.
- **`enter` while a turn runs queues**: the message waits above the box as a
  `↳` row with edit and remove, and goes when the turn ends. Edit puts the
  message back under its chips, images included, when nothing is being
  written; otherwise the draft stays and the message is left in the history.
  `esc` walks the ladder (`agent::ladder`, under the question card below): a popover, the
  `/` or `@` list, a
  question's safe choice, the shell card, the aside card, a running turn, then
  the text on the second press within two seconds; the grey send button under a
  question does nothing. `tab` indents nothing in a message.
- **One session per window**: a setting chosen or a message sent before the
  first reply shares the one reservation of the session's id, so a choice made
  in the same breath as a message lands on the session the message runs in.
- **The tray's transient words** are for what a fact cannot say: the armed
  `esc`, `enter queues while the turn runs`, a refusal, a saved default, a
  command the app does not have yet. A choice that works says nothing: the
  tray's own fact moving is the answer, shown at once and put back if the agent
  refuses.
- **The model menu's `enter` swaps the running agent and saves the model as
  the default**, as the TUI's model sheet does on `enter`, and as every other
  setting menu saves its choice. The provider menu chooses nothing by
  itself: a provider chosen opens the model menu on its models (the lists
  the provider menu fetched are handed on), and the model chosen there is
  the swap. The tray's provider stays the one in use until then.
  The lists are fetched live and read again while one loads; what each
  answers is noted as its provider's health, which the tray and the
  provider menu mark (§7). The model in use is the one the session runs,
  not the saved default. The row of a provider that lists no model says why, in
  the reason alone (`present::Frontend::App`'s words: no terminal key), and
  links to Providers, a Settings section, which opens on that provider (#462): keys are entered there and are
  kept in the OS keyring, never in the config file.
- **Only open-ended overlays have a filter** (#530). A filter earns its room
  where the length of the list depends on the user's data and can grow
  without limit; a fixed set or a read-only report has nothing to narrow, and
  a filter row over three choices invites typing into nothing. The ruling:

  | Overlay | Filter |
  |---|---|
  | Palette (§9.13) | yes |
  | Files (§9.14) | yes |
  | Model (its search field) | yes |
  | Provider | no |
  | Mode | no |
  | Profile | no |
  | Effort | no |
  | Clear, and every asks-first sheet | no |
  | Status (read only, it scrolls) | no |
  | Meter card (§9.19) | no |
  | Image lightbox | no |
  | Commit dialog | no |
  | Add menu, and its Skills and Plugins submenus | no |

  A sheet's `filterable` is set by the builder that makes it
  (`popovers.rs`, as `Filter::Open` or `Filter::None`, an argument of
  `Sheet::new` so a new builder cannot compile without choosing; Model is
  open), never derived from how many rows it has, and the filter row
  is drawn only for an open one.
  On a sheet without a filter, letters never filter: a letter moves the focus
  to the next row that can be chosen whose label starts with it (any case,
  wrapping past the end, a locked row skipped; a letter nothing starts with
  leaves the focus), as a macOS menu does; repeating a letter walks the rows
  that share it. `space` does nothing there (the Add menu's submenus' switches
  flip on `enter`);
  `↑↓`, `enter` and `esc` are as everywhere. The terminal keeps its letter filter on
  every sheet (tui.md §9.12). Help's Popovers rows say it: letters search the
  model list and jump elsewhere.
- **Commands**: `/model`, `/mode`, `/effort`, `/thinking` and `/profile` open
  their popover (their arguments are not read yet); `/context` opens
  the meter's card and `/compact` compacts, `/aside`, `/retry` and `!cmd` the cards', the setting
  commands Settings', `/resume` the sidebar's search, and `/status`, `/skills`,
  `/clear` and `/copy` are §10's. Every command the terminal lists is in the app.
- A menu's focused row is `raised` alone (no `›`), and the menu hangs over
  its fact (§9.12). The first design hung every popover from the composer's
  box, which grew past the window's edge whenever the composer sat
  mid-window or the window was short, so they were centred on a scrim; with
  the composer at the bottom, the tray's choices are menus again, the
  model's last (it was the one centred popover left), and a menu's list
  scrolls inside the room above its fact. With the composer in the middle of
  the column (the welcome, §9.16) a menu that would be cut above drops under
  its fact where the room is. `esc`, a press outside or a second
  press on the fact closes it.

### The Add menu

The composer's `+` (§9.1) opens a menu over the composer's box (its bottom
6 px over the box's top edge, its left edge on the `+`'s; under the box when
the composer is in the middle of the column and the room is below), the tray's
menus' shape (§9.12), 260 px; `app-add-menu-dark.png` and `-light.png` are
its references. It took the place of the tray's `Commands` button, which
only opened the palette. Each row is an icon, its name and, on the right,
its key or the submenu's chevron:

- **Add files or photos** (`⌘U`, `Act::AttachFiles`, also in the File menu)
  opens the platform's file chooser, any number of files; what it answers is
  attached as a drop is: an image as its `[Image #N]` chip and card, any
  other file as an `@path` mention at the caret. A cancelled chooser adds
  nothing; either way the text has the keyboard after.
- **Add folder** opens the chooser on folders; each is an `@folder/`
  mention, the `/` written as the `@` list writes one, and the agent reads
  it as the folder's listing (`agent::at_expand`, which already took a
  folder, inside the workspace or not), so nothing new was needed in the SDK.
  A folder dropped on the composer is mentioned the same way.
- **Slash commands** writes a `/` at the start of the text, before what is
  written, and shows the `/` list (§9.13), as a `/` typed there does: the
  one chosen goes in place of the slash's word and nothing runs.
- **Skills `▸`** and **Plugins `▸`** each open a submenu beside their row,
  240 px, its bottom on the row's: a switch for each skill or plugin the
  session finds (`capability_skills::sheet::entries` and
  `capability_plugins::sheet::entries`, read when it opens, project skills
  first as Settings › Skills lists them), what it does as its tooltip, drawn
  as Settings' small switch (`ok` on, `hint` off, so an off switch shows on
  a lit row too) but answering nothing itself, so the menu keeps the
  keyboard; a plugin that cannot be switched (shadowed, refused) is locked,
  its state its tooltip; `No skills` or `No plugins` when there is none; and
  under a rule `Manage skills…` or `Manage plugins…` behind the gear, which
  closes the menu and opens that Settings page. A switch goes through its
  capability's one flow (`ops::run(Command::Switch)`, `/skills on|off`,
  `/plugins on|off`), is written to the user's config as the page's switch
  is, and the agents rebuild from it (`settings::jobs::reload_agent`); the
  submenu stays open and redraws from the file, and a refusal or a failed
  rebuild is said in the tray. Switches, not ticks: a skill or a plugin is
  on or off, as on its page. Skills take the Skills section's scroll and
  Plugins its piece (`Page`), the same meanings.

One row is lit at a time, and none when the menu opens: the pointer moves
the highlight (there is no second hover tint), and the keys go on from it;
the first `↓` lands on the first row and the first `↑` on the last
(`Sheet::quiet`, which the tray's menus do not use: theirs open on the
choice in use). On Skills or Plugins, `→` or `enter` opens the submenu with
the keyboard and its first row lit, and in it `←` or `esc` closes it alone
and gives the keyboard back to the menu; the pointer on the row opens it
without taking the keyboard, and on another row closes it, except on its
way to the submenu: while the pointer stays inside the triangle from where
it left the row to the submenu's near edge (`add_menu::heading_for`), the
rows it crosses neither light nor close the submenu, as a macOS menu does.
A submenu that had the keyboard (a press on one of its rows) gives it back
to the menu when the other replaces it. A press outside both closes both;
a press on the `+` closes the menu without opening it again; the `+`'s
tooltip is not shown while its menu is open. The choosers are asked through
a test seam (`platform::Choosers`), so the window tests answer them without
a system dialog.

How the first build went wrong, found in use and each pinned by a window
test (`tests/screenshots/add_menu.rs`) that fails with the old behaviour:
the first row was lit on opening and the pointer lit a second beside it
(three with the submenu's first), and `↓` skipped the first row; the menu
hung 6 px over the `+`, which is inside the box, so it covered the box's top
edge; the pointer crossing Slash commands on its way to the submenu closed
it; an off switch's `line` track vanished on a lit row; and a submenu that
had the keyboard took it with it when the other replaced it, so `esc` did
nothing.

### The context meter's card

The meter is a pill of a ring and its percent; a press on it, or
`/context`, opens a card (§9.19) of what the next request carries.
`app-context-card-dark.png` and `-light.png` are its references. How it
differs from the first design, and why:

- **One card, no inspector, and a way to the details.** The first design's
  inspector (a centred popover with a stacked bar of four parts, what
  compacting would free, Compact now and Engine and limits…) is gone: the card
  is the one quick view of the context, and what the inspector held is
  Settings › Context (§10), which the card's one row, `Context details…`,
  opens. `/compact` still compacts (`AgentOp::Compact`; the transcript
  gets its `Compacted` notice and the meter its new count from the agent's
  events, and a refusal is a notice above the conversation), from the
  composer and from that page's button. The card has no button but that row
  and never takes the keyboard; it is one of the surfaces `esc` and `⌘W` close
  first, and opening a menu, the palette, the `@` picker or the lightbox
  closes it.
- **The parts come with the count.** `AgentEvent::ContextUsage` carries a
  `ContextSplit` (system prompt, tool definitions, messages) that adds up to
  its `used_tokens`: between turns the breakdown `/context` lists, during a
  turn each counted request (`RunEvent::RequestCounted`) split by the run's
  estimate and scaled to the count. So the card is never a second report
  fetched when it opens, its rows always add up to its figure, and it follows
  a running turn as the ring does. Only the agent's events move the meter
  and the card. A live test asserts the card's parts equal the real agent's
  `/context` report, and that `/compact` makes both smaller.
- **The words are the SDK's.** The part names (`ContextSplit::parts`) and the
  `~39.1K` counts (one decimal below a hundred of a unit, `K` and `M`,
  `present::approx_tokens` and `present::context_used`) are `agent`'s, so
  another frontend shows the same words.
- **Colours from the tokens.** The parts are `muted`, `ahead` and `tag_path`,
  the bar's track `raised`, the ring's track `hint`; no colour is the card's
  own.

### The Settings sheet

The sheet (`clients/app/src/views/settings/`, its sections and commands in
`sections.rs`) differs from the first design, and adds, as follows.

- **Everything the TUI's sheets reach is the SDK's.** The provider form's rows
  are `agent::provider_form` (the key field with every reason a key is not
  used, the variable, the engine and protocol pickers, and `Form`, the model
  both clients drive), the key rules and the key write are
  `agent::provider_ops` (`KeyJob`, run on a thread of its own: the key field
  says `saving…` and nothing else changes until the keyring answers, as in the
  TUI), capabilities are `agent::capability_rows`, the MCP form is
  `agent::mcp_config`, the logs' fields are
  `agent::settings_fields`, effort, mode and profile are `agent::choices` and
  `agent::commands::plan`. Moving them out of `clients/cli` changed no golden
  screen. So the words are the TUI's, where the first design's sketch differs: the
  list says `no API key` where it says `no key needed`, and a key the
  keyring holds for another address says `key not used (entered for another
  address)` in the list and `not set` in the field, with the reason under it.
  A project config that moves a provider's address shows `key not used
  (project config)` and the same `Not used in this project: …` note as the
  TUI.
- **Rows.** A page is rows of two kinds (`views/settings/kit.rs`). A **switch
  row** (`kit::row`: Capabilities, the headless switch, the Effort page's
  Thinking, the Editor page's Notifications and Sound, Logs' Logging, Export
  spans and Capture payloads, a provider's Strict tool calls, an MCP server's
  trust, a capability's boolean settings) has the name in `text` over its
  description in `muted`, both on
  the left and wrapping, and the control on the right, vertically centred. A
  run of rows (`kit::rows`) has a `line` rule between one row and the next,
  none after the last. The switch carries no `on` or `off` word: its colour
  (`ok` when on) is the state, and its accessibility label is the row's name.
  A capability that cannot be turned off keeps `locked` in italic `hint`
  (`kit::locked_word`) where its switch would be. The Effort page's Effort row
  and the Logs page's Level row are the same row with a single select
  (gpui-component's `Select`, 160 px) where the switch would be, as are the
  Defaults page's Provider and Model rows (320 px, the Model's searchable); the Level
  row says under its name what the chosen level logs, and its drop-down of
  the six names opens over the page, the chosen one checked. A **text field**
  (`kit::field`: every box, and the Editor page's macOS row, which holds a
  line and buttons) has its label in `muted` over the box
  and the note under it in its tone, all as wide as the page less 24 px, so
  nothing wraps in a label column of its own (there is none). A row of
  buttons is as it was. The Providers and MCP servers lists keep their
  300 px and the form beside them; only the form's rows follow this. A
  choose-one list (`kit::choice`, the `●`/`○` rows: Permissions, Profiles,
  a server's transport) is not a switch row and is
  drawn as before, as is its `locked` row.
- **A secret.s box** (`kit::secret_box`: a provider's API key, a key a
  server is owed, a capability's secret setting, an MCP server's bearer
  token) is masked as typed and has an eye at its end (`Chrome::Reveal`, in
  `muted`, `{key}-reveal`, tooltip and accessibility label `Show what was
  typed`): a press shows what was typed in clear and turns it into
  `Chrome::Conceal` (`Hide what was typed`), which masks it again. The press
  keeps the keyboard in the box and is not a leaving of it, so it saves
  nothing. As the TUI's `ctrl+r show` (tui.md §6), the reveal is part of the
  edit: leaving the box (`enter`, the focus moving away, a press outside it),
  saved or not, masks it again, and a stored secret is never read back into
  it, so there is nothing of it to show.
- **Providers** is a 300 px list (name over its key words, `err` when the key
  is not used, `+ Add provider`, `saved to ~/.lulu/config.yaml · API keys in
  the OS keyring`) and the form of the chosen provider. A text field saves
  when it is left (`enter` or the focus moving away) if it changed; a refusal
  puts the saved value back and says why on the status line under the page; the
  key field is masked and empty again once saved. The two pickers (Protocol,
  Engine) open inline under their field instead of in a drop-down. A new
  provider holds its fields until `Create provider`. `Delete provider…` asks
  on the button row, with what the deletion does not undo (`Still resolves:
  cloud default, no saved key.`), and says `<name> comes from this project's
  config; remove it there.` instead for a provider only the project declares.
  Deleting the provider that served the model in use says `pick another in the
  Model popover` where the TUI says `the Model tab` (`present::Frontend`).
  Test connection answers on its own line next to the button when it
  passes (`reachable · 12 models`) or is being asked. A failure is a pill
  under the button row (`provider-test-problem`: a dot, one short line of what
  is wrong and where, `Not reachable at localhost:9090`, and `▸` when there
  are raw words behind it), the same pill an MCP server's `Error` is
  (`kit::problem_pill`); pressed, it shows those words, as the transport or
  the server said them, in the mono face under it (`provider-test-details`).
  The details close when another provider is chosen or the test runs again.
- **Defaults** is the saved default model as two selects under the page's
  note: **Provider** (`defaults-provider`) and **Model** (`defaults-model`).
  The Provider select only chooses whose models the Model select lists (a
  provider that does not work has its name in `err` with the faulty glyph
  (§5) after it); it saves nothing, and the page starts again from the
  default's provider each time it is opened. The Model select lists that
  provider's models, read live as the model popover reads them, and is
  searched: a search field is at the top of its menu, and what is typed
  narrows the models (case-insensitively, anywhere in the id). Choosing a
  model saves it as the default at once, with its provider, and says nothing;
  only a failure speaks. While the list loads the Model select is shut and
  says `loading models…`, and for a provider that lists none or fails, `no
  models`; the default's own id is the select's item whenever its provider is
  the one browsed, so it shows what is saved even when the server is down.
  Under the rows, a provider that fails has its `defaults-problem` pill (the
  same pill as above; pressed, `defaults-problem-details` shows the raw words)
  and **Fix in Providers** (`default-fix`) opens its form; one that lists none
  has the button alone. `esc` in an open searchable menu (the Model's, the Appearance Font's) shuts the
  menu and not the sheet. **Effort and
  thinking**, **Permissions** and **Profiles** choose the saved defaults, with
  the TUI's rows (the effort is for the default model's provider), except
  Effort and thinking, which is two rows and nothing else: **Thinking**
  (`effort-thinking`), `Turns reasoning on or off.` and a switch, and
  **Effort** (`effort-effort`), `How much the model reasons; kept while
  thinking is off.` and a select of the levels (`agent::choices`). Where the
  engine or model offers no switch or no level, the row says `locked` and its
  description is the TUI's reason. The page names no provider or model: it
  sets the default. The tray's popovers choose for the session in front of
  you, as lists. A saved default rebuilds the
  agent from the config, as the TUI's `ReloadConfig` does.
- **Context** (`views/settings/context.rs`) is what the session in front sends
  and what it may send, in three blocks, each under a heading in `hint` (a
  heading is not a row a search goes to; the rows under it are). **This
  session** is drawn only while a session is in front: `14% used` (the
  percent at the heading size, strong, `warn` past the proactive mark) with
  `~39.1K / 262K` on the right, then `Window: 262,144 tokens, reported by the
  engine` (`agent::present::limit_words`, how the window was known: reported
  by the engine, set in config, and the rest), the card's bar (§9.19), a row
  for each part with its swatch and count on the right (System prompt with
  `~0.3K of it is the workspace and skills` under it, Tool definitions,
  Messages with `3 turns`), the plan's three rows (`agent::present::plan_rows`:
  Reply room, Thinking allowance, Tool result cap), `Compacts itself at ~209K,
  80% of the window` (`WindowPlan::compact_trigger`), and the row **Compact
  the conversation**: what compacting now would do (`Folds 4 turns (~12.3K)
  into a summary of ~1.2K and frees ~11.1K`, or `Nothing to compact yet.`)
  and, when there is something to fold, a `Compact now` button that runs
  `/compact` through the window (`Workspace::compact_then`; the sheet says
  `Compacted 42 messages → 6` or the refusal under the page, and is the only
  place that does: no notice in the conversation. While one runs the button
  is replaced by `Compacting the conversation…`, so a second press sends
  nothing). The row is drawn as soon as a session is in front and reads
  `reading…` until the agent's report arrives; a report the agent failed to
  give is asked for again at the next draw. The figures
  are the card's (`meter::Card`, the tray's last count); the rest is the
  agent's own report of the next request (`AgentOp::ContextReport`, what
  `/context` reads), asked when the page is drawn and again whenever the count
  moves, a save rebuilt the agent or a compaction ended. **Limits for this
  model** are three boxes saved as each is left, through the terminal's call
  (`agent::model_ops::settings::save`, then the agent is rebuilt as a default
  is): **Context window**, **Reply room** (`max_tokens`) and **Thinking
  budget** (`reasoning_budget`), the names the terminal's Model settings use
  too (`Field::label`; the plan's rows beside them say `Reply room` and
  `Thinking allowance`), for the model of the session in front, or the default
  model when the session has none or none is in front (a note over them says
  which). What the boxes show, the `Window:` line and the hints are read from
  the config of the session's own folder (the user's file with that folder's
  project config over it, `Saver::config_in`). A blank box is automatic: its
  placeholder is `automatic · 262,144` and the hint under it says what
  automatic gives (`Blank is automatic: 262,144 tokens, reported by the
  engine.`), read from the model's facts with that one field blank and the
  others as configured (`model_ops::settings::automatic`), so a blank box's
  hint is what is in force. A project's config cannot set these three (the
  loader keeps them to the user's own file, `project_providers`), so nothing
  overrides a blank box. A save changes that one field of the user's own file
  and nothing else, so what a project's config sets is never copied into it;
  for a setting a project may set (the terminal's Model settings: temperature,
  top p and the like) the verdict on an override is read from the session
  folder's project file (`model_ops::settings::project_settings`), not
  compared between merged configs: where it sets the field to something other
  than what was typed (or the box was cleared) the session keeps the project's
  value, and the save says so (`setting_overridden`: `… saved in your config,
  but this project's config sets it to 0.9, which wins here`). The terminal's
  Model settings say the same words as the page: a refusal, a limit saved and
  an override. A value the resolver
  would ignore is refused, with words that say why, and saves nothing: not a
  whole number, `0` for a reply room or thinking budget, a window outside 1 to
  100,000,000 tokens. With no model at all the block says `no model yet:
  choose one in Defaults`. **Compaction** is the
  compaction capability's own row and switch, the Capabilities page's, saved
  by the same call (`toggle_cap`), and absent where the app has no registry.
  The plan's thresholds (where compaction fires, where old output is shed) are
  the plan's and are shown, never edited. `/context` still opens the card; the
  section has no slash command of its own.
- **Skills** (`views/settings/skills.rs`)
  lists the skills of the session in front, by its profile and folder, under
  **Project** and **Global**: every skill a switch row, on or off, a global
  one too (none is locked); its note says its trust and folder (`Asks before
  it loads · .lulu/skills`), then **Trust** or **Untrust** for a project
  skill, **Open in editor** and **Reveal** for any, and **Remove…** for one
  in lulu's own folders, which asks on the row (`Remove skill <name>? Its
  folder is deleted.`, Remove and Keep). Under **Folders**, each folder the
  session lists, lulu's first, then every convention's (`off` unless the profile
  or the user turned it on), then the ones the user added. A convention's, or
  one the user added, is a switch row with its words (how many skills it holds,
  `none`, `missing`, `off`) as the quiet note under its name; the switch turns
  it on and off in the config, and its skills come in or go with it. A folder
  the user added also has a plain **Remove** beside the switch: it asks
  nothing, since no file is touched and the folder can be added back. Lulu's
  own folders and a plugin's keep a row with their words alone, as a plugin's
  skills follow the plugin. **Add folder** and **Reload** end the rows. The
  Add folder row (`Choose a folder to read skills from`) has a plain **Add
  folder…** that opens the system's folder chooser, folders only and one, one
  chooser at a time, and refuses while a key is being saved. What a chosen folder
  comes to is `capability_skills::ops::pick`, the same for any frontend with a
  chooser: a folder inside the session's first project folder is added as a
  project folder by its path from the project (so picking a repository's
  content never makes it always trusted), any other as a global one, and with no
  project every one is global; one already listed is not added twice, an off
  folder with a switch is switched on, and one that is on, lulu's own or a
  plugin's is refused in words that name its row (`<label> is listed already.`,
  `<label> is lulu's own folder; lulu always reads it.`, `<label> is a plugin's
  folder; its skills follow the plugin.`), said in the status line; so are the
  project itself, which is no skills folder, a folder in another of the
  project's folders (`<path> is in <folder>, another folder of this
  project; lulu reads project skills only in <first>.`: as a global folder its
  content would be always trusted), and a folder whose spelling the
  config would read back as another one (inside the workspace, one named `~`
  would come back as the home's). The answer is dropped when the sheet is gone. The typed form
  `/skills folder add <path>` keeps its own rule (an absolute path is global).
  Under **Add a skill**, a Name, where it goes (Global: lulu's own folder in
  the Lulu home; Project: the project's
  `.lulu/skills`, trusted to what lulu writes) and **Create skill** (or
  `enter` in the Name field), which writes it and opens its `SKILL.md` in the
  editor (`app.editor`; when nothing opens it, the status line says so). The
  words and every change are `capability_skills::sheet` and
  `capability_skills::ops::run`, the terminal's and the editor's too; a change
  is written and the agent rebuilt, as every page's is, and nothing is written
  or removed while a key is being saved. `/skills remove <name>` asks on the
  skill's row and brings it into view. The skills are read once (`Found`) and
  kept until the page changes them, the session in front changes, or the
  section is opened again, not at each draw. The search finds each skill and
  folder by name (`index::skill_rows`, from what the page last read), and the
  Add folder row. A long path wraps at its slashes inside
  its row (a single name wider than the row is cut at the row's edge), and a
  crowd of folders keeps each row, its switch and its Remove apart
  (`a_crowded_skills_page_keeps_its_folders_apart`); the boards `app-skills` and
  `app-skills-crowded` show both.
- **Security** (`views/settings/security.rs`) is the SDK's page
  (`agent::commands::security::page`, the words the terminal's Security tab and
  an editor's `/security` report show) in five groups. **Sandbox**: io's
  sandbox settings as switches and text rows (`sandbox`, `sandbox_network`,
  `sandbox_secrets`, `sandbox_processes`, `sandbox_writable`), saved as the
  Capabilities page saves them (`capability_rows::set_setting`), under a note
  that says whether the sandbox is in force here and by what. When it is on but
  refuses every command (the app run from a binary inside its own workspace,
  such as `target/debug/lulu-app`), the note says so in a few words and a first
  fact row, `Commands cannot run`, gives the reason with the fix on its detail
  line; the settings below stay. While `sandbox`
  is off the four under its switch have no effect, and the page's model marks
  them (`Row::dormant`): each is drawn dimmed (`theme::dimmed`) with its saved
  value, its switch disabled (`kit::switch_disabled`) and the writable field not
  editable (`kit::input_box_disabled`), and the group's line `Applies when
  Sandbox is on.` stands under them (`security-footnote`); turning Sandbox on
  gives the rows back as saved. Where the platform has no sandbox these rows are
  not listed, and nothing is dimmed. **Permission
  mode**: the Permissions page's choose-one list again (`security-mode`),
  saved as the same default. **Guards** and **Protected places** only state
  facts (what each guard reads and what the mode in force does on its finding,
  lulu's own folders and what that mode does with a delete or a write there:
  Manual and Auto ask, Bypass refuses a delete and runs a write), as plain rows
  under a heading the search finds; nothing in them can be changed. The page
  is the session in front's: its own mode (what `⇧⇥` or the composer set, not
  only the saved default) and its project's folders, and a choice of mode here
  is that session's, saved as the default too. It is built once and kept
  while the config, the registry, the mode and the folder are as they were,
  since building it reads the disk. **Keys** is a choose-one list of where
  provider keys are kept (`security-keys`: `OS keyring` or `Environment`,
  `key_store` in the user's own config), saved without rebuilding the agent
  and saying it applies at the next start; under it an `In force now` fact while
  this run differs from the saved choice (a change not yet started, or
  `LULU_KEYRING`, which wins), then the keyring and its service as facts (the
  keyring row says `off (key_store: env; …)` where it is off by choice, not that
  the machine has none). Under `Environment` a plugin's or MCP server's declared secrets are read from lulu's own environment too (see the plugin keys under Plugins). The choice is read from the file's YAML alone, once at
  start (`boot` hands the one read of the user's config on), so a file that does
  not load as a whole keeps it, and one that cannot be read keeps keys on the
  environment, with a notice at start. `/security` and a bare `/sandbox` open the page;
  `/sandbox <on|off>` as before. Boards: `app-settings-security` (the top) and
  `app-settings-security-guards` (scrolled to its end); the top again with Sandbox
  off, `app-settings-security-sandbox-off`.
- **Capabilities** are switches, in the capability's own groups (`Core`,
  `Context`, `Tools`, `Search and web`), each with its own name and
  description; a capability that cannot be turned off says `locked`; one with
  settings has a `Settings` button that shows them under its row, a locked one
  too. io's row keeps only `bash_foreground_secs` there and says `The
  sandbox's settings are on Security.` with an **Open Security** button
  (`capability-security-open`); the sandbox's switches are on Security (below). A number a
  setting refuses (not a whole number, `0`, above its cap) is a refusal like the
  providers': the box shows the saved value again and the status line says why
  in `err`, in the SDK's words (the label, then why: `… must be between 1 and 20.`,
  `agent::capability_rows::set_setting`); an empty box is not a refusal
  but a clear, back to the setting's default. **Web search**
  chooses the one web search uses among the plugins that declare a
  `web_search` alias (each with where its claim stands, from
  `agent::capability_rows::web_search_members`, as the TUI lists them; choosing
  a plugin turns the other claimants off), says `Lulu has no web search of
  its own.` and the `lulu plugin add` line when no plugin does (or, while the
  config switches web search off here, that it does:
  `agent::capability_rows::web_search_notice`), and holds the keys of a
  plugin's server under its row (masked, never read back). **MCP servers** is a
  list (transport, trust and how each is doing; a server that failed has its
  name in `err` and the faulty glyph (§5) after it in place of the word
  `error`, and no error text: the list stays short) and the
  server's form. Over the form's fields is a **Status** row: `Connected`,
  `Not connected`, `Not loaded` or, for a server that failed, an `Error` pill
  (`kit::problem_pill`, shared with the Defaults and Providers pages) that shows
  what the server said, whole and in the mono face, when it is pressed. Beside it is **Test**, which connects to that server alone and lists
  its tools (`McpCapability::test_server`; what is loaded stays as it is). A
  test that fails puts its error in the pill; one that passes says how many
  tools it found, and has MCP read the servers again if the list said the
  server failed. The form has the TUI's fields, notices and delete question; an HTTP server's **Bearer
  token** is a masked box (`••••••••` when set, kept as saved; typing after
  the mask or an empty box changes it) and **Bearer token from env** the name
  of a variable, which a Dock launch has no shell to set; a change is written and then
  MCP reads the servers again. What must not change under a running turn says
  `Finish or cancel the current turn before …`.
- **Editor and notifications** and **Logs and telemetry** keep the app's own
  preferences in the Lulu home's config through the config writer:
  `app.editor`, `app.notifications`, `app.sound` (a new `app:` section in
  `sdk/config`; a project's config cannot set it, the merge drops it, since
  `app.editor` names the program a path opens in). The editor
  is an application's name or its bundle's path (`open -a`), empty is the
  default text editor (`open -t`), and one that starts with `-` is refused (on
  Linux and Windows it is a command, §13 "Platforms");
  the transcript's links read it at once. Notifications and sound are saved and read by the code that posts a
  notification (§13). Under the Notifications switch a row, **macOS**, says
  what the system allows Lulu to post (`authorization::Authorization`, the one
  place that asks): *macOS allows notifications for Lulu*; *Notifications for
  Lulu are turned off in macOS* with **Open System Settings…** (the
  Notifications pane on Lulu's row, by bundle id); *macOS has not answered yet*
  with **Ask macOS** (before the first answer), and with **Ask macOS** and
  **Open System Settings…** when macOS answered with an error and no decision
  (below); and outside an app bundle (`cargo run`, the headless boards)
  *Notifications need the Lulu app: build it with just bundle*, with no button.
  With Lulu's own switch off the row says *Lulu's notifications are off* and
  the app does not ask macOS. There is no "not asked yet" state: the only call
  is `requestAuthorization`, which prompts the first time and then reports the
  answer: `granted` is Allowed; `granted` false with no error is turned off;
  `granted` false with an error is the error case. Reading the settings
  without asking (`getNotificationSettings`), or the error itself, would need
  `unsafe`, and the workspace forbids `unsafe`. The error case was seen from
  the bundle: the handler fires within 40 ms with an error and `granted` false
  while usernoted's alert panel (the prompt) comes to the front; what the
  error means is unconfirmed (the hand check of #494), which is why that row
  offers both buttons. **Only three things ask**: launch (with the switch on,
  the default, once per launch), turning the switch on, and **Ask macOS**,
  so the first real notification is never the one that asks. Opening Settings
  and the app coming to the front do not: macOS raises its prompt again each
  time it is asked while the person has not answered, which would be a prompt
  on every focus; they redraw the last answer, so a change made in System
  Settings shows after the next ask or launch. Logs and telemetry are the TUI's
  Logs tab: the switch, the level (a select under the switch), the telemetry
  fields, applied at once, and a Log files row naming the folder the daily
  files go to, with a folder icon button (`kit::icon_button`, 30 px) whose
  tooltip is `Show in Finder` (`Show in Explorer` on Windows, `Show in file
  manager` on Linux).
- **Appearance** (`views/settings/appearance.rs`, the look of §4) is one page,
  and every control on it is one `Look` put in force and saved as
  `app.appearance` (`SettingsSheet::set_look`). Its rows, in order:
  - **Colour mode**: three pictures (`kit::picture`, ids `colour-mode` 0 to 2,
    labelled System, Light and Dark), each 88 × 56 in a 6 px box on a `line`
    border inside a 2 px ring that is `text` when chosen. The drawing is the
    room in that mode, and System is the two modes' halves. A picture has no
    word under it: its label is its tooltip and its accessibility label.
  - **Theme**: a select of the presets (200 px), each item an `Aa` chip in that
    preset's own colours, then icon buttons: **Import a theme from the
    clipboard** (`Chrome::Import`), **Copy this theme** (`Chrome::Copy`) and,
    only while a colour is adjusted, **Put <preset>'s colours back**
    (`Chrome::Revert`).
  - A note (`appearance-mode-note`) says that the three boxes below are the
    mode on show's, and that the other mode keeps its own.
  - **Accent**: a select of the preset's accents and `Custom` (130 px), which
    gives the box the keyboard (and leaving it unchanged puts the select back), then the colour pill.
  - **Background** and **Foreground**: a colour pill each.
  - **Font**: a searchable select (220 px, `Find a font`) of Inter, System and
    the installed families.
  - **Font size**: the row's words are `How large the window's text is. 14 is
    the default.` Then a select (160 px, `appearance-size-select`) of `Default
    · 14 px`, then `13 px` to `17 px`, one item for each size of
    `TextSize::RANGE`; the open list ticks the current item. While the size is
    14 the closed select shows `Default · 14 px`, otherwise the size (`16
    px`). Choosing a size saves it and puts it in force at once, and says
    nothing in the status line. `Default · 14 px` and `14 px` both give the
    default; `14 px` chosen at the default changes nothing and the select
    shows `Default · 14 px` again. The select follows `⌘=`, `⌘−` and `⌘0`
    (§10 and the View menu) at every draw, as the other selects follow their
    setting, so it never keeps a place the size has left. The size is saved as
    `app.appearance.font_size`: unset is 14 and writes nothing. The field is
    a whole number from zero, so a word, a negative number and a number with
    a fraction (`-1`, `15.5`) fail the config read. A whole number outside 13
    to 17 is drawn at the nearest bound and logged, and the file keeps it as
    it is until the next time Settings › Appearance saves, which writes the
    bound (a save of another setting writes the file's value back as it was); 14 written
    in the file is the default and is left out on that save. The size is not
    in the `lulu-theme-v1:` line, so a copied theme and an imported one keep
    the size in force.

  `kit::hex_field` is one pill, 124 px wide and as tall as a control, with round
  ends, `surface` and a 1 px `line` border that is `hint` while its box has the
  keyboard. Its left end is a 22 px button holding a 14 px round dot of the colour
  in force, so a stepped colour is seen as drawn; a press on the button opens the
  colour picker below the pill. The box is borderless and holds `#rrggbb`. A box
  shows what was given or the preset's own colour; an empty box clears it. Leaving
  a box saves it (`save_colour` parses the text and `take_colour` puts it in
  force and saves it, the same path the picker's pick takes): a colour the mode
  cannot serve, or that is not `#rrggbb`, is refused on the status line in `err`,
  and the box shows the saved colour again. A colour that was stepped is seen in its pill's dot,
  which holds the colour drawn; the row's words are unchanged. The status line says `Theme: <preset>.`,
  `Accent: <name>.`, `Accent saved for dark mode.`, `Accent is <preset>'s again
  in dark mode.` (a box cleared), `Your colour adjustments were cleared.`,
  `Font: <font>.`, `Theme copied.`, `Theme imported: <preset>.` (with `Its
  font, <name>, is not installed here, so the font stays.` when the line names
  a font that is not installed) and `<preset>'s colours are back.` for Reset.

  **The colour picker** (`views/settings/picker.rs`, which names no colour; the
  colour model and the paints are in `theme/picker.rs`) is the popover that a press
  on a colour's dot opens. It hangs under the pill, its top right corner 4 px under
  the pill's bottom right one, and is 240 px wide and 194 px tall: `surface`, a 1 px
  `hint` border, 10 px radius, 12 px padding and the popovers' shadow. Where the
  window has no room under the pill for its height and the 4 px (Foreground, at the
  smallest window, 680 × 640), it hangs over the pill instead, its bottom right
  corner 4 px over the pill's top right one; where there is room in neither, on the
  side with more. The side is chosen from the pill and the window, never by the
  panel flipping at the same corner, so it does not cover the pill. It has two
  surfaces, one above the other, 12 px apart. The square is 216 × 144 px with 6 px corners:
  saturation runs left to right and brightness bottom to top. Its handle is a 14 px
  round ring, 2 px wide in white or black (whichever shows more on the colour),
  filled with the colour. The hue strip is 216 × 12 px with round ends; its handle
  is 16 px and round, filled with the pure hue and ringed the same way. The handle
  of the surface that has the keyboard is 2 px larger. A press lands on a surface
  up to 8 px beyond its edges, and towards the other surface only half way across
  the 12 px between them, so a press is the nearer surface's. The square and the
  strip are sliders to a screen reader, with their values (`Saturation 70%,
  brightness 20%`, `224°`). The panel has no text. It opens on the colour given,
  not the one drawn, with its handles on that colour, and saves nothing. The dot
  again closes it, another colour's dot moves it there (the pick in force in the
  picker it leaves is saved first), and a press outside closes it. A press on a
  dot is that dot's, and a press in the box of the colour the picker is open on is
  the box's: the picker stays open and the box has the keyboard. The panel covers
  the rows next to it (below it, or above it where it hangs over the pill), so a
  dot under it cannot be pressed until the picker is closed
  ([backlog](../backlog.md)).

  A press on a surface jumps the colour to that place, and a drag follows the
  pointer, outside the surface too, until the button is let go. Each change is put
  in force in every window at once, unsaved, and the colour is saved when the drag
  ends (`Accent saved for dark mode.`). Arrows move the colour: left and right change
  its saturation on the square (a hundredth of the square's width) or its hue on the
  strip (a degree), and up and down its brightness on the square; `shift` makes each
  step ten times as large. `tab` goes between the two surfaces. A held key puts each
  step in force, and the colour is saved when the key goes up. `enter` and `esc`
  close the picker, keeping the colour (`esc` before the sheet does, §6). Closing
  the picker, or the sheet, saves a colour that is in force and not saved yet. While
  it is open the handles follow a colour typed in the box, once it is taken (`enter`
  or leaving the box). A change of mode, a scroll
  of the page or leaving the section closes it.

  A background is clamped. Its handle stops at the nearest colour its mode serves,
  by the rule that typing a background is held to (§4): dark moves it straight down
  in brightness; light moves it up while the top edge serves, and otherwise left
  along the top edge towards white. During a drag the place the pointer asked for is
  remembered, so a hue that serves it again brings the colour back, while the
  handles show the colour that is in force, the nearest one the mode serves; when
  the drag ends, the colour is the one shown and the remembered place is that
  colour's. The first time a press or a key press reaches a refused place, the
  status line says why in the words typing gets, and it does not say it again on
  every move. Those words show while the button is down, and give way to
  `Background saved for dark mode.` when it is let go.

  The search index (`views/settings/index.rs`) names these rows under
  Appearance: **Theme** (`A preset, its colours and the font`), **Colour mode**,
  **Accent**, **Background** and **Foreground** (each also found by its key,
  `a.accent`, `a.background`, `a.foreground`, so a typed key finds its box) and
  **Font** and **Font size**, all under the **Visual style** heading.
- **The sheet**: Settings is a sheet over the window, not a window of its
  own (below, §9.12): one at a time (opening it again shows the section asked
  for, and asking for Help replaces it, and whatever else is up closes first);
  `⌘,`, the menu item, the corner's
  Settings button, the palette's Settings rows (`Section › Row`, from
  `sections::Section`) and the nine commands open it (`/settings` on the
  section last shown, Providers at first, kept for the run only); the model
  popover's `Providers…` link and the row of a provider that lists no model
  open Providers on that provider. It keeps no size, and an `app-state.json` an
  earlier build wrote with one still loads. `⌘W`, the `×` and a press on the
  scrim close it, and `esc` does too, after what is open in it: a list, a
  delete question, a field in hand (§6).
- **Departures from the TUI that stay the window's**: a text field saves on
  leaving, not on `enter` alone; two edits cannot overlap a key write (`Still
  waiting for API key save; nothing was changed.`); there is no `Still waiting
  for config reload`: each save sends its own reload, in order.

### The question card, the problem buttons and the cards

The question card, the buttons after a problem, the shell card and the aside
card, and how they differ from the first design:

- **The SDK holds what they are; the window holds how they look.** The
  question (`agent::question`: the choices, `Choice::SAFE`, the title, the
  mode's reason, the preview, what a deny settles), the `!cmd` runs
  (`agent::shell`: finished, saved, skipped, the parts that go with a
  message, the card's tail), the aside (`agent::aside::Asides`), the order of
  `esc` and of `enter` on an empty composer (`agent::ladder`) and the buttons
  after a problem (`agent::present::Problem::ways`) are the SDK's, and the
  terminal calls the same code with its goldens unchanged. The window adds
  the buttons, the keys and who has the keyboard (`views/transcript/cards*`).
- **A revert's question has two choices.** The pane's revert (and any revert
  the agent asks) is a call named `revert` that no session rule covers
  (`SessionRule::for_call`), so the card offers Allow once (`y`) and Deny (`n`)
  and no `Allow … for this session` (`a`): each revert puts back a different
  file, and allowing one must not allow the next. The pane says what the
  revert will discard before it asks (§14), so the card is the second look.
- **The question card has the keyboard while it is up and nothing is open
  over it**: `y`, `a`, `n`, `↑↓`, `enter`, and `esc` is the safe choice, a
  deny, which stops the turn. The palette and a tray popover are open
  surfaces: while one is, the card does not take the keyboard from it and
  reads no key but `esc`, so a letter typed into a filter never answers (a
  question that arrives while one is open waits behind it), and `esc` closes
  the surface before it answers (rung 2 before rung 3). Whatever closes a
  surface hands the keyboard to the text, and the next frame gives it to the
  card, so the question is never left with keys that do nothing. The answer
  goes to the agent as the permission capability's own op
  (`AgentOp::answer_approval`); a deny settles the step through the reducer at
  once (`Prompt::settle`, the one place, which the TUI calls too), so it reads
  `└ Denied by you` before the call's own end can arrive. (A call lulu itself
  held back, `agent::Held`, is no failure and no denial: its step row reads
  `held by lulu` with the notice glyph in `muted`, not the circled cross, and
  the row under it is lulu's one line for the guard; the Trace card has no
  edge for it, shows the notice glyph at its right end, and its caption's
  `Why` fact gives the same line.) The composer is
  disabled with `Answer the question above to continue`, and the grey send
  button does nothing. The meter's card and the pane are open surfaces too: the
  pane is the TUI's detail view, so it gives way when the agent's question
  arrives (as the terminal closes its detail view), and `esc` closes the pane, then
  the palette, the meter's card or a popover, before it answers (rungs 1 and 2).
  A question the pane's own run raises (a revert, a commit) shows on the same
  card with the pane's call id; a deny there sends the stop and settles nothing
  of a turn, since none runs, and the pane's own run ends it.
- **The live line gives way to the card** (as the first design draws it): the step
  the question is about says `waiting on you` in `warn` where its ring would
  turn, and the card is the one place for the eye. The preview is the diff
  through the transcript's block (folded as it folds, `… N more lines` opens
  the rest), `$ command` with `in <dir>`, or one line. `why am I asked?`
  opens the mode's reason as a sentence and says where to change the mode,
  and under it, for a command, how the shell guard read the line
  (`Prompt::reading_rows`, in the command's face and `hint`): each program
  with what it was read as, its arguments and where each lands, and what it
  found.
  A question in another session is the sidebar's `waiting on you` marker and a
  notification (§13): the card is the front session's.
- **Problem buttons are on the latest problem only**, while nothing runs: the
  first button is primary (`Resume`, `Try again`, else `Start over`), and
  `enter` on an empty composer is the first button where the TUI has an
  `enter` for it (resume, try again): a second stall has none, here or there.
  `Resume` sends the message `continue`, `Start over` and `Try again` are
  `/retry` (the notice `Running the last question again from scratch.`, a turn
  nobody asked for), `Try another model…`, `Change provider…` and `Cap the
  context window…` open the Model popover, `Compact the conversation` is
  `/compact` through the command dispatcher, like the menu and the palette (the notice is the reducer's `Compacted`). The States screen shows two problems
  with buttons; an older problem has been answered by what came after it, so
  the app draws the buttons on the last one only.
- **`!cmd`** runs at once with no approval, in a turn or between turns. It runs
  in the folder of the session it was typed in (`Workspace::folder`, where the
  session's `bash` starts). A window has one folder for each project, so the
  same `!pwd` prints two folders, and never the one the app was started in,
  which is `/` when the Finder starts it. A session whose folder is gone ends
  the run as a failed step that says so and runs nothing. The run is its own
  process group, killed whole at the 2-minute timeout, what the shell started
  with it. Its
  card sits above the queue with the run's row, its size and `open in the
  pane` (a link to the pane once the run's row is in the conversation), the tail of the output (the
  last rows after `… N more lines`), Save into the conversation (primary) and
  Skip. `enter` on an empty composer saves, `esc` skips (rung 3), sending or
  queueing a message with the card up saves it. A saved run goes with the next
  message as a text part of its own after the words, exactly as the TUI sends
  it (the test compares the parts), cut to the window's tool-output budget; a
  run that ended during a turn waits in the card and is printed after the
  turn's rows. A run still going stops with the conversation or the window,
  or with Stop: the send button is the square Stop while a command runs (a
  click then stops it instead of sending, `enter` still sends), and
  `esc` and Stop do the same as the TUI's `esc` (tui.md §6.2, §9.18,
  `agent::shell::Runs::stop`): a command going stops before the turn does, so
  with both running the first Stop (or `esc`) stops the command and the next
  stops the turn. The run is dropped, which kills the shell and what it
  started, and ends as the stopped step, printed like any run (during a turn,
  after the turn's rows) with no card, since it kept no output.
  Before the first turn a run, a notice or a kept aside belongs to a turn of
  its own that nobody asked for.
- **`/aside question`** opens its card at once and asks a side agent
  (`agent::aside::ask`, the sanitizer on its answer); the card shows the
  question as typed, `Thinking`, the answer as prose or the reason, and Keep in
  the conversation (only once there is an answer) / Dismiss. `enter` on an
  empty composer keeps, `esc` dismisses (after the shell card), a newer
  question replaces it and an answer to a gone card is dropped. The composer
  keeps the keyboard throughout. `/retry` is built with the buttons and says it
  waits while a turn runs.

## 10. Commands, Settings and Help

tui.md §10's enum is the app's: one list in `sdk/agent`; the palette and
the menu bar read it; the app advertises what the TUI advertises.

Two of the window's own acts have no command and no key: **Create project**
(`Act::CreateProject`: the File menu under Open project…, the palette's `Sessions › Create project`) and **Edit project**
(`Act::EditProject`: the palette's `Sessions › Edit project`, for the
project in front; a header's Edit project… asks for its own). Both open
the dialog of §9.20. `/project` is the same dialog from the composer and the palette
(`Builtin::Project`, scope `TuiAndApp`: the terminal shows and edits the record
with it, [tui.md](tui.md) §10, and ACP does not list it); it is Edit project for a folder
with a record and Create project for one with none. Typed with words after it
(`/project add <path>`), it says `In the app, /project opens the project dialog; add and remove folders there.`
and opens the dialog. A worktree's dialog is its owning primary's. A skill or plugin command named `project` is hidden, as in the terminal, and said so once at the start.

`/model`, `/mode`, `/effort`, `/thinking`, `/profile` and `/context` open
the tray's popovers. `/settings`, `/provider`, `/capabilities`, `/mcp`,
`/websearch`, `/logger`, `/telemetry`, `/skills`, `/security` and `/sandbox` open the **Settings
sheet** on their section (`/websearch <name>` chooses that one instead, saved
as the default, through `agent::capability_rows::web_search_ask`, the terminal's
and the editor's flow): a sheet over the window (`⌘,`, §9.12), sections on the left in four groups, each with its icon (§5) (Model: Providers, Defaults,
Effort and thinking, Context; Agent: Permissions, Security, Profiles, Capabilities, Skills;
Integrations: MCP servers, Web search; App: Editor and
notifications, Appearance, Logs and telemetry), the section's content on
the right. Providers is a list and a form: each field saves as you leave
it, the key goes to the OS keyring and never to the file, Test connection
answers on its own line, Delete asks.

**Search.** A field heads the section list, `Search` in `hint` with the search
icon in `hint`, the palette's filter at 13 px (`sheet::search_field`, one for
both sheets), and it has the keyboard when the sheet opens, so a letter typed
searches at once, as in Help. No page field has the keyboard on open, a
provider's form from a link included (it is shown, not entered), so nothing is
taken from a form, and choosing a section (a click, or a row found that has no text box of
its own) hands the keyboard to the field. In Settings it matches an index of every row the pages draw
(`views/settings/index.rs`): each switch row, each text field and each
choose-one list by its heading, with its section, its name (the label the page
shows), its description or note where it has one, and the id the page gives
it. The rows a page always draws are one table (`index::statics`) beside the
pages; the rows that depend on the config are added from its data when the
sheet searches: each provider and each MCP server by name, each capability by
name and description, each Web search member, and the settings of a capability
(open under its row), named for
their label with the capability for description and given the setting's own id.
**A result is listed only if the sheet can land on it now, and landing puts the
sheet in a state that draws it.** A row only some providers, servers or models
draw is tied to that kind (`index::Needs`): Strict tool calls to a provider that
speaks the OpenAI protocol; an MCP server's Command, Args, Env and Env from to a
stdio server, URL, Bearer token, Bearer token from env, Headers and Headers from
to an HTTP one (their ids are shared, so the kind decides which form is open),
and the other form fields to any server; the Effort page's Thinking and
Effort rows to a default model that has them; the Context page's three limits to a model (the session in front's, or the
config's default) and its Compact the conversation row to a session in front
(`index::Needs`, `index::Front`). Landing opens one of that kind (the
open one if it is, else the first in the config), and a config with none of that
kind does not list the row. Landing never replaces a new provider's unsaved draft
(Add provider): while one is up the search lists no provider's own row, a form
row lands in the draft where the draft draws it (Strict tool calls only for an
OpenAI-protocol draft), and a row it does not draw is not listed
(`index::over_draft`). A page's rows and the table are kept in step by a
test (`the_index_and_the_pages_agree`): it draws every page, each form and each
capability's settings, and fails on anything drawn that a search can go to (a
row or field, a heading, a list of choices) that the table does not name, with a
short list of exceptions it states, on a table row no page draws, and on a row
with a text box whose box is not drawn. Matching is the palette's
(`agent::commands::fuzzy`: starts with, holds, letters apart, and a word of the
description; `palette::find_settings` is `palette::matching` over the index)
over the section, the name and the description; the sheet holds none of the
values the palette shows at the right of a row (`none` for an empty effort is
not a row's name), so it matches words only. While the field holds text the
section list gives way to the rows found, best first and grouped under their
section's name, the typed letters in `accent` medium; the first row is the one
`enter` opens, `↑ ↓` move over them (the field's own `↑ ↓` have no use on one
line) and the list scrolls to the marked row as it moves, as the `@` list's
does (§9.14), and a click opens a row too. Opening a row shows its section and
clears the field, and then goes the rest of the way: a provider or a server
opens its form; a row of a page (the index's id) is marked (a 2 px `accent` bar
at its left and no fill, so a switch's off track stays readable, the words kept
where they were) and the page scrolls the least it takes to show it
(`kit::Aim`: the element reports where it was laid out, and the next frame
moves the page's `ScrollHandle`; a row taller than the page shows its top);
a text box (Name, API key, Editor, Endpoint, an MCP server's Command and so
on) takes the keyboard, a switch, a field with no box and a list cannot, so
they are marked and in view, a list by its heading or, with none, its first
choice, which is scrolled to and not marked. The mark stays until something
is pressed or another section shows. A server's fields are in its form, so
a server of the field's transport opens (above). With no match the list says `No setting
matches`, and `enter` opens nothing. The field is not one of the page's: it
saves nothing, and the sheet's `esc` ladder starts with it (clear the field,
then an open list or question, then a field being edited, then the sheet). Everything the TUI's sheets say
(tui.md §9.12, the key and address rules included) holds; only the shape
changes. The tray's popovers save as they choose, as the sheet does.

`/keys` and `/help` open the **Help sheet**: Keys (every binding by
context, the key first on each row), Commands (every slash
command with key, alias and description), What each tool does
(each tool's label and description, read from the started agent's tools:
`Catalog`), About (the app icon, 72 px: the tile rounded as the icon's is, with the mark in it, §4; then the version, the tagline `agent::present::TAGLINE`, and at the foot a licence line, `MIT OR Apache-2.0 · Third-party notices`, which opens `THIRD-PARTY-NOTICES-lulu-app.md` in the repository, on `main`, in the browser).
One sheet at a time: opening it again shows the section asked for, and
asking for Settings replaces it. Its search field heads the section list and
has the keyboard whichever section is on show (About too), so letters narrow
the lists at once; it takes `esc` (clear the search, then close). The one field
narrows Keys, Commands and What each tool does together, by the words of a
row (`help::keeps`: every word of the query somewhere in the row, without
case), and with text in it the list is what the three kept, each under its
section's heading and only if it kept a row, so `⌘O` finds its binding and
`/settings` its command from the same field (the Keys rows still under their
context); with none, `No key, command or tool matches`. About is not
searched: a search leaves it for the rows found and `esc` brings it back. The
lists no longer have a filter of their own, and a section chosen starts
unsearched. Every key and every command is
built, so Keys marks no row and the sheet has no "not available yet" notice
for a command, and a command with no arm in
`Workspace::run_builtin` does not compile. The Help menu, the
corner's Help button and `?` on an empty composer open it too (`?` is typed
anywhere else). The list scrolls; the first design's `… 9 more` is that scroll. A skill runs
from the palette's Skills group or as `/name`.

`/status`, `/skills`, `/clear`, `/copy`, `/title` and `/archive` do what the terminal does with
them, reached through the SDK and the one dispatcher
(`Workspace::run_builtin`, `views/sheets.rs`), from the composer and the
palette:

- **`/title <words>`** names the session the sidebar lists (#517): the
  words and the notice are `agent::title::set`'s, as the TUI's and an editor's
  (`Session titled: <name>`); with nothing saved yet it says to send a message
  first. The sidebar's Rename is the same call.
- **`/archive`** puts the session away as the terminal's does
  (`agent::sessions::archive_current`: `Archived <title>`, or why not, in the
  SDK's words; with nothing saved yet it says to send a message first, and while
  a turn runs or waits it refuses, `Session <id> is in use…`) and clears the
  view as `/clear` does, the saved session kept and marked. Opening an archived
  session, from the sidebar or its search, takes it out of the archive and the
  tray says `Restored <title>` (the agent's load does it,
  `AgentOp::LoadSession`).
- **`/status`** opens a read-only popover (§9.12, "read only") of `agent::status_report`'s rows, the groups of the terminal's
  sheet in its order (Project, Model, Limits, OpenAI, Capabilities, Checks,
  then Warnings), each fact a labelled row: `changed files` is among the
  capabilities', counted from the io capability's record alone
  ([frontends.md](frontends.md)). The agent is asked (`AgentOp::StatusSnapshot`)
  and the popover says `reading the status…` until it answers; it opens on the
  first warning. A fact's value wraps, so it is read whole; the line under the
  list is `report.note()` (`No warnings: …` or `Warnings: …`). Facts are rows the
  cursor stops on, and `enter` does nothing.
- **`/skills [text]`** and the palette's row open the Settings sheet on
  **Skills** (below, "The Settings sheet"); `text` is the sheet's search, so
  `/skills reload` lands on Reload. The forms `new <name> [--project]`,
  `remove <name>`, `trust`, `untrust`, `on` and `off <name>`, and `folder add`,
  `remove`, `on` and `off <path>`, are carried out on the page as the terminal
  carries them out, in the skills capability's words (`capability_skills::ops`);
  `remove <name>` asks on the skill's row, and `folder remove` asks nothing. The
  first design's Skills popover is gone: a skill is managed where the other
  settings are.
- **`/plugins [text | form]`** opens Settings on Plugins, its search holding
  `text`, or carries out a form of
  `capability_plugins::ops` (`reload`, `on`, `off`, `trust`, `untrust`,
  `remove <name>`) on the page, as the terminal carries it out: the change is
  saved as the default and every running agent rebuilt from it, so the
  plugin's hooks, skills and servers follow in one step; `remove` asks on the
  plugin's row.
- **Settings › Plugins** (the Agent group, after Skills) lists the plugins the
  session in front finds and the ones the registry offers. The header has the
  title, **Refresh** (it looks in the plugin folders again, as `/plugins
  reload` does, and asks the registry for its index again) and **Add plugin**,
  a split button. Its face opens the Add panel at the top of the page: one
  text box (a name from the registry, a folder or a git address), **Global** or
  **Project** (Project only when the session has a project), **Install**
  (it reads `Installing…` while it runs) and the install's report, the lines of
  `AddReport` (in `err` when the check failed or nothing was installed). Its
  chevron opens a menu: **New plugin…** (a name box, then
  `install::new_plugin`; the new plugin's row opens, with its folder: no file
  manager is started unasked) and **Open plugins folder**. The
  menu hangs from the split button's bottom right corner, right edges aligned;
  a click outside it, the chevron again or `esc` closes it. Under **Project** and **Global** (each only when it has a plugin;
  with none the page says `No plugins yet. Install one from the registry
  below, or with Add plugin.`) each plugin is a row two lines of text high
  (54 px): a 32 px tile with
  two letters, the first of each of the name's first two parts (`lulu-brave`
  is `LB`, so the plugins of one family do not all wear its letter), tinted by
  a stable hash of the name over eight theme tokens (`Tokens::tint`); the name
  with the one state the switch cannot say beside it (`Entry::pill`, the most
  pressing first: `Check failed`, `Asks before it loads`, `Needs key`, and
  `Shadowed` or `Not supported` for a plugin with no switch; a plugin that
  asks says that before its key, which is of no use until it loads); its
  description on one line, ending in an ellipsis; and its switch. Each fact is
  said once: the switch says on and off (being off is never a pill, and the
  name of a plugin that is off is in `muted`), and a missing key is the pill,
  never words after the description, where they would be the first cut. The pointer lights the whole
  row, and a click opens it in place as one card (`surface`, a `line` border;
  a closed row keeps the border's room, so its tile and name stay put; every
  row stands 8 px off the next, opened or closed, so two opened cards are as
  far apart as two closed rows). An opened plugin lulu may remove has **Uninstall** (the trash
  icon and the word, a plain button) beside its switch: the click is the
  answer, so it removes the plugin at once. The card is
  a grid of lines, each a 72 px label in `hint` and its value beside it,
  starting under the plugin's name, and only the lines the plugin has:
  **State** (a plugin with no switch: why, in full, `Not supported: …` or
  `Shadowed by a global plugin of the same name`, since its row's one line
  cuts a long reason); **Trust** (a project plugin: `Asks before it loads` or `Loads without
  asking`, with **Trust** or **Untrust** at the right); **Key** (one per key
  its servers are owed, below); **Hooks** (one muted line per hook: matcher,
  timeout or `async`, the last check; a failed check and a refused entry in
  `err`); **Runs** (one per server it bundles: its name, the pill `egress
  proxy` when lulu guards it, its command line in the code face on `sunk`,
  read-only, with `${PLUGIN_DATA}` for its data folder, and under it why it
  runs outside the OS sandbox when it does); **Contains** (its skills and
  servers by count, with what would load them said once when the agent reads
  none, `1 skill · 1 server · loads when switched on`, or `not loaded` when no
  switch of the plugin's would, as with the plugins capability off, then one
  muted line for
  each thing the loader found about them, `type invalid: MCP is off: …`); and
  **Folder** (the plugin's own folder in the code face). A typed `/plugins
  remove` asks on the row, and the answer that removes is the red one
  (**Remove** or **Keep**), so red on this page means something is wrong. Under **From the registry**, with the registry's name
  (`camiloazula/lulu-coding-agents-plugins`) at the right of its title, are the
  registry's plugins that are installed in neither scope: a tile, the name
  with its latest version, the description and **Install** (global, from the
  index the page holds; the row then moves up into Installed). The index is
  fetched off the UI thread (a `git clone` through the person's own
  credentials: seconds, and it may fail) and kept for the page's life; while
  it loads the section says `Looking in the registry…`, and when it fails one
  quiet line says why and that Refresh tries again. An install runs on the
  bridge and reloads the plugins and the agent when it ends. The rows are
  `capability_plugins::sheet::entries`, the registry's are
  `sheet::available`, and the installs are `install::add`; the page maps
  nothing itself. The app sets `RegistryFeed::Network` when it starts, and a
  test sets `RegistryFeed::fixed`, so no test reads the network. It follows
  the settings pages' scale (`Slot`, `Type`, `space`) and its sentence-case
  headings. A crowded list keeps each plugin's lines apart
  (`a_crowded_plugins_page_keeps_its_lines_apart`), and the boards
  `app-plugins` (three project plugins in three states, a global one,
  `redact-paths` opened, and the registry's rows) and `app-plugins-empty` (no
  plugin, the registry's rows) show it in both themes. A plugin whose server is owed a key (`agent::server_keys`) shows it in its opened row, on a **Key** line: a masked box that names the key while it is empty, under it the key's state in a word (`KeyRow::state_words`: `Set`, `Missing`, `Optional: none set`) and the address to get it at, in `err` when the server cannot be called without it or the keyring cannot be read, and **Forget** beside a kept key. Where the keyring is off by choice (`key_store: env`) the Key line is one read-only line instead, `KeyRow::state_words` (`From $BRAVE_API_KEY · set`, `From $BRAVE_API_KEY · not set — export it before starting lulu`, in `err` while the server cannot be called without it), with the address to get it at under it, and no box, no eye and no Forget: the variable is the key's own name (for a server the user configured), or the one `capabilities.mcp.configurations.secret_env` maps it to in the user's own config, and a server reads it once, when it starts. A **plugin's** key is read from no variable until the user allows it: the line says `Not read until you allow it: Use $BRAVE_API_KEY` and the button of that name beside it (`KeyRow::use_label`) writes the mapping to the user's own config and rebuilds the agent; once allowed the button reads `Stop using $BRAVE_API_KEY` and takes it back. The plugin's opened row also has an **Asks for** line (`ServerSecrets::asks_for`: `lulu-exa/local: EXA_API_KEY (Exa API key)`) naming the variables its servers declare, before anything reads one. The flow is checked by `a_plugins_key_under_env_waits_for_use` (no board). A missing one is the row's `Needs key` pill (`warn`; quiet while the plugin is off, since it calls nothing, and behind `Asks before it loads` for a plugin not yet trusted). The board `app-plugins-keys` has one plugin with a key set and one without. The same boxes are on the MCP servers page (a plugin's server is listed after the configured ones, by the name the model is shown and `/status` prints, `agent::mcp_config::server_name`: the name MCP gave a server that is loaded, else a plugin's main server by the plugin's name, another by `plugin/server`, the main server by `plugin/plugin` when a configured server that MCP runs has the plugin's name; the row and its accessible label say the name, while what the row opens and the keys it holds stay the server's id; its form its keys) and under a plugin on Web search, each under a label that names the key, so the empty box says what to do with it (`Paste the key`, `Paste a new key`). The words `/status` and the terminal print (`key missing: <label>`) are for where nothing names the key beside them. `Chrome::Refresh`
  (Lucide's `refresh-cw`) is the Refresh button's icon; the plus is
  `Chrome::Add`'s and the chevron `Glyph::Unfolded`'s.
- **`/clear`** sends `AgentOp::NewSession`, as the terminal does (it stops a
  running turn and answers with `SessionCleared`), and clears the view at
  once: the transcript, the cards, the queue and the pane go, and the session
  has no id until its next message reserves one (the saved session stays as
  it was, and the next one starts its own record of the files its tools
  change). Until the agent answers, the old turn's events are dropped and
  nothing is sent (a message written meanwhile is queued), so a message queued
  behind the turn can never run under the old id. The tray says `Conversation cleared.`. While a turn
  runs it asks first, in a popover ("asks first") whose focused row is `Keep
  the conversation`; `Clear the conversation` stops the turn. When the agent
  has stopped, the view is cleared all the same and the tray says `The local
  view was cleared, but the agent is unavailable.`.
- **`/copy`** puts the last answer on the clipboard, scrubbed of what a
  terminal would obey (`sanitize_text`), and the tray says `Copied last
  response to clipboard (N chars).`, or `Nothing to copy yet.`. `/copy N`
  copies the answer N from the end (`Transcript::answer_back`: `/copy 2` is the
  one before the last; a turn counts only when it has an answer, so one of
  steps alone, or one that stopped short, whose last words were narration, is
  passed over by `/copy` and `/copy N` alike), `Copied response 2 from the end
  to clipboard (N chars).`; the decision and its words are the SDK's
  (`commands::plan::copy`), so the TUI reads them the same. It is the
  keyboard's way to what the copy controls of §15 copy under the pointer.

## 11. Screens

The design's record is its screenshots, as [tui.md](tui.md) §11's is its golden
screens (the first design's mockups, the canvas "Lulu app design" and its eleven
boards, were removed when they landed; they are in git history before #463).
Each board is a headless render (macOS, Metal, 2×) of a scripted session on a
held clock, so it is the same on every run, in `tests/screenshots/`
(`harness = false`, `main` on the main thread, as gpui-kit's own render
tests): the test writes it to `target/screenshots/` and compares it with the
reference committed in `docs/design/app-screens/`, in dark and light. A
reference is a PNG named `app-<board>-dark.png` or `-light.png`.

A pixel counts as different when a channel is more than 4 of 255 away; one
difference fails the run, which names the board, how many pixels and where, and
writes `-diff.png` (the render with the differing pixels red) beside the
render. The run fails too when a board was not rendered or a reference belongs
to no board. A change to what the app draws is a change to the references, in
the same pull request:

```sh
cargo test -p lulu-app --test screenshots -- bless
```

renders the ninety-five boards again and writes the references that no longer match
(and removes those that are no board's); read the PNG diff in the pull request
before committing it, as the TUI's goldens are read. `-- job` renders only the two
boards of a wait on a background job (`-- job bless` writes their references),
and `-- switchers` the tray's four boards (its three menus and `app-tray-long-model`),
with their flows (`-- switchers bless` writes their references).
A board that shows a path
makes its folder under `/tmp/lulu-boards`, the same on every machine. The
run's home (`HOME`) is `/tmp/lulu-boards/user`, and its Lulu home is `.lulu` in
it, where a user's is, so a board spells the Lulu home's folders as a user
sees them (`~/.lulu/skills`, `~/.lulu/plugins/…`). The folder is emptied each time the board asks for it (and only a folder directly
under a real `/tmp/lulu-boards` is: a link in its place is refused), so what an
earlier run or another fixture left there cannot show. A run holds an exclusive
lock on `/tmp/lulu-boards/.lock` from start to end, with its pid written in the
file, so two runs take turns and a waiting run names the one it waits for, once
a minute. Neither waits forever: a run still going after 30 minutes is hung and
ends itself, failing, which frees the lock, and a run that has waited 30
minutes gives up, naming the holder. The run checks its guards before it draws
a board. To see two runs take turns:

```sh
cargo test -p lulu-app --test screenshots & cargo test -p lulu-app --test screenshots; wait
```

Both pass; one prints that it waits. The
rest of the suite asserts on the rows, their labels and values, by id and what
a click does, and writes further stills (below) that are not compared.

Ninety-five boards, a hundred and ninety references (each board is `app-<name>-dark.png` and
`app-<name>-light.png`):

| Board | Reference files | Window | Shows |
|---|---|---|---|
| Empty session | `app-empty-dark.png`, `app-empty-light.png` | 1440 × 900 | Two projects in the sidebar, one session running and one waiting in the other project (Needs you above them lists the waiting one); the welcome: the mark above the setup row (the project button, its branch, the Worktree box), the composer with its tray in the middle of the column and a little above its middle, and the chip under it (the files the last session changed), over the neurons held still on the sidebar's colour |
| Project menu | `app-workspace-menu-dark.png`, `app-workspace-menu-light.png` | 1440 × 900 | The welcome with its project button pressed: the menu over it listing the two projects with their branches in mono on the right, the session's ticked, and `Open folder…` with `⌘O` under a rule |
| Working | `app-working-dark.png`, `app-working-light.png` | 1288 × 900 | Two earlier turns, each your message in its bubble, its work folded to one row (`3 steps · 8.1s`), its answer and its footer, the current turn open with its thought, its three reads folded, two edits and a running `Run`, the live line (the critter hammering, its still frame, 44 px wide, then the word and the time) and a queued message with edit and remove |
| Done | `app-done-dark.png`, `app-done-light.png` | 1288 × 900 | The finished turn, its work folded to one row (`▸ 6 steps · +A −D · 24.8s`) between its message and its answer, its answer and footer saying `2 files changed`; its message, a bubble at the column's right, carries a dropped PNG, a thumbnail inside it under the words (§15); the two earlier turns keep their answers and footers under their folded work as it does; its answer has a paragraph that wraps around two inline code spans |
| Working, unfolded | `app-working-unfolded-dark.png`, `app-working-unfolded-light.png` | 1288 × 900 | The Working board with the first turn's work opened: its work row turned `▾`, and the work's rows, a read, a line of narration and two reads, behind a 1 px `line` rule between the message and the answer (§15) |
| Working, with the pane | `app-working-pane-dark.png`, `app-working-pane-light.png` | 1440 × 900 | The review pane beside the transcript on the running `Run`: the Steps tab, the step row and where it is in the walk (`17 of 17 · turn 3`), the Details section under it (`Running`, when it started, `14s so far`), and the lines the command has printed so far under its command (§14) |
| Wait on a job | `app-job-wait-dark.png`, `app-job-wait-light.png` | 1288 × 900 | The third turn on a background job: the `Run` that sent `just verify` to the background, with the `background` tag after its command, and the `Wait` after it reading `Wait for just verify` (the command in mono, as a `Run`'s, cut by the row's width), running, its meta `running 14s · output in the pane` (§9.6) |
| Wait on a job, with the pane | `app-job-wait-pane-dark.png`, `app-job-wait-pane-light.png` | 1440 × 900 | The review pane on that running `Wait`: the Steps tab, the step row `Wait for just verify`, a `Started by` row under it that opens the `Run` (`Run: just verify`), and the content `$ just verify`, a blank row and the lines the job has printed since the model last saw its output; the `Run`'s own pane lists `Waited on by` the waits (§14) |
| Done, with the pane | `app-done-pane-dark.png`, `app-done-pane-light.png` | 1440 × 900 | The footer's `2 files changed` opened on the Changes tab: the toolbar with Revert all… and Commit 2 files…, two files, the first one open on its diff against its base, each with its `…` menu (§14) |
| Terminal tab | `app-terminal-dark.png`, `app-terminal-light.png` | 1440 × 900 | The Done session with the pane open on its fourth tab (`Terminal`, active, with no count beside `Steps`, `Changes 2` and `Files`) and the keyboard in it, no toolbar: the grid is an emulator fed a fixed byte fixture, not a shell (`Workspace::feed_terminal`; no pty, nothing runs). A prompt with `ls --color` (directories bold blue, a program bold green, a link cyan, an archive red) and `git log --oneline --color` (hash yellow, refs bold cyan, green and red); the sixteen colours as text and as swatches, normal then bright, which differ between the two pictures (the palette follows the theme, §14); a strip of the cube, the 24 greys and a truecolor ramp, which are the same in both; bold, italic, underline, dim, strikethrough and inverse; and the prompt that waits with the cursor after it, a thin beam in `accent`, held steady for the picture (the keyboard is in the tab) |
| Approval | `app-approval-dark.png`, `app-approval-light.png` | 1288 × 900 | The question card with its three buttons and `why am I asked?`, the step saying `waiting on you`, the composer disabled with the grey Stop |
| Approval, risky | `app-approval-risky-dark.png`, `app-approval-risky-light.png` | 1288 × 900 | The question card on a command the gate judged risky: a `warn` row under the command for each finding, `<reason> · <target>`, and two choices, Allow once and Deny, since no rule covers it (§9.11) |
| Approval, two projects | `app-approval-sessions-dark.png`, `app-approval-sessions-light.png` | 1440 × 900 | The sidebar marking this session and another project's as waiting, both in Needs you and in their projects, and that session's question as a notification with Allow once / Deny / Open session |
| Close ask | `app-close-ask-dark.png`, `app-close-ask-light.png` | 1440 × 900 | `⌘W` pressed on a session whose turn runs: the card centred in the window on its scrim asking `Close “Refactor the bridge”?`, with Close session, Keep open and the keys `⌘W` closes and `⏎` or `esc` keeps (§13) |
| Project dialog | `app-project-dialog-dark.png`, `app-project-dialog-light.png` | 1440 × 900 | Edit project over two projects, the first named `LULU` by its project in the sidebar: the name `lulu`, the folders `~/Development/lulu-coding-agent` marked `primary` and `~/Development/milo-guards` with its remove `×`, Add folder…, Cancel and Save (§7, §9.20) |
| Open project | `app-project-open-dark.png`, `app-project-open-light.png` | 1440 × 900 | `⌘O` over two workspaces, before a folder is chosen: `Open project`, Main folder with `No folder chosen` and Choose… ringed in `accent` (it has the keyboard), Other folders with Add folder… dimmed, an empty Name, Cancel and Open dimmed (§9.20) |
| Model popover | `app-model-popover-dark.png`, `app-model-popover-light.png` | 1440 × 900 | The tray's model pressed: the model menu over it, the search field with its placeholder, the server in use's models as a plain list, the one in use ticked in `accent`, the pointer's row `raised`; the tray's `openai ⌄ │ model ⌄` |
| Provider popover | `app-provider-popover-dark.png`, `app-provider-popover-light.png` | 1440 × 900 | The tray's provider pressed while the server in use does not answer: the provider in `err` with the alert icon in the tray, and the provider menu over it with the one in use ticked in `accent`, the providers that do not work (no key, a key not used, the server down) in `err` with the alert icon, and `Providers…` under a rule |
| Effort popover | `app-effort-popover-dark.png`, `app-effort-popover-light.png` | 1440 × 900 | The tray's reasoning pressed on a server that declares its levels: the brain before `Low` in the tray, and the effort menu over it, `None` to `Extra` by their titles, `Low` ticked; no title, filter, detail line or keys row (§9.12) |
| Tray, long model | `app-tray-long-model-dark.png`, `app-tray-long-model-light.png` | 1440 × 900 | The tray of a session on a local server named `splash` serving `unsloth/Qwen4-35B-A3B-GGUF:UD-Q4_K_M` at `Extra`, in a column wide enough for the profile (§7): the mode, `splash ⌄ │`, the model cut with an ellipsis inside its 220 px with its chevron whole, the brain before `Extra`, `Agents` whole behind its icon and the meter; the pointer on the model, `raised`, with its whole id as the tooltip |
| Add menu | `app-add-menu-dark.png`, `app-add-menu-light.png` | 1440 × 900 | The composer's `+` pressed: the Add menu over the composer, Add files or photos with `⌘U`, Add folder, Slash commands, Skills with its chevron, and Plugins with its chevron, opened and lit: the submenu beside it with `session-notes` on and `turn-log` just switched off, and `Manage plugins…` behind the gear under a rule (§9.1, "The Add menu") |
| Context meter card | `app-context-card-dark.png`, `app-context-card-light.png` | 1440 × 900 | The meter pressed at 14% of a 262K window: the ring's arc in `accent`, the card over the meter with `14% of context used` and `~39.1K / 262K`, the bar of its three parts and their rows, `~1.4K`, `~7.6K`, `~30.1K`, and under a rule `Context details…` behind the gear (§9.19) |
| Image lightbox | `app-composer-image-dark.png`, `app-composer-image-light.png` | 1440 × 900 | A press on the first attachment's card in the composer: the lightbox centred in the window over its scrim, a panel that fits its image (the 160 × 112 image drawn at its own size in a box, the panel the title row's least width, 320 px), `Image` in semibold and `shot.png · PNG · 160×112 · weight` in `hint` on its title row (§9.1, §9.12) |
| States | `app-states-dark.png`, `app-states-light.png` | 1100 × 900 | Notices, a `/retry` turn with a rejected draft and a failed run, two problem blocks with their buttons, the shell and aside cards with buttons, two attachments in the composer, bypass in the tray |
| Palette | `app-palette-dark.png`, `app-palette-light.png` | 1280 × 820 | `⌘K` over `mo`: Commands with keys beside names, Settings, Skills, Sessions across projects matching transcript text |
| Settings sheet | `app-settings-providers-dark.png`, `app-settings-providers-light.png` | 1280 × 820 | The main window under its scrim and the sheet at 1040 × 720 in the middle of it: the search field over the sections, the Providers list, Groq's form with a key that is not used, Test connection answered |
| Settings sheet, Defaults | `app-settings-defaults-problem-dark.png`, `app-settings-defaults-problem-light.png` | 1280 × 820 | The Defaults page with the default's provider down: the Provider select showing `Local Ollama` in `err` with the faulty glyph, the Model select showing `qwen3-coder` dimmed, the `Not reachable at 127.0.0.1:11434` pill with its details open in the mono face and **Fix in Providers** beside it |
| Settings sheet, Context | `app-settings-context-dark.png`, `app-settings-context-light.png` | 1280 × 820 | The sheet on the Context page of a session at 14% of a 262K window: the headline, the window's source, the bar, the three parts with the project's share and the turns, the plan's rows, where it compacts, what compacting now frees with its button, the three limits with their automatic values, and the compaction switch (§10) |
| Settings sheet, Editor and notifications | `app-settings-editor-dark.png`, `app-settings-editor-light.png` | 1280 × 820 | The sheet, with the Editor box, the Notifications switch and, under it, the macOS row in its outside-a-bundle state (the headless boards run outside one): notifications need the Lulu app, no button; the other states are asserted, not drawn |
| Settings sheet, Security | `app-settings-security-dark.png`, `app-settings-security-light.png` | 1280 × 820 | The sheet on the Security page: the sandbox's switches with the note on what is in force, and the permission mode's three choices (§10) |
| Settings sheet, Security, Sandbox off | `app-settings-security-sandbox-off-dark.png`, `app-settings-security-sandbox-off-light.png` | 1280 × 820 | The Security page with Sandbox switched off: the switch off, the four settings under it dimmed with their saved values and their switches and field not usable, and `Applies when Sandbox is on.` under them (§10) |
| Settings sheet, Security, Guards to Keys | `app-settings-security-guards-dark.png`, `app-settings-security-guards-light.png` | 1280 × 820 | The same page scrolled to its end: what each guard reads and does in the mode, the protected places, and the keyring and its service (§10) |
| Settings sheet, Appearance | `app-settings-appearance-dark.png`, `app-settings-appearance-light.png` | 1280 × 820 | The sheet on Lulu's Appearance page with the Theme menu open: the four presets, each with its `Aa` chip |
| Appearance, Tokyo Night | `app-appearance-tokyo-night-dark.png`, `app-appearance-tokyo-night-light.png` | 1280 × 820 | The Appearance page under Tokyo Night, with the accent typed as `#3d59a1` and drawn stepped (its dot shows the colour drawn), over the Done session behind the sheet's scrim |
| Appearance, Catppuccin | `app-appearance-catppuccin-dark.png`, `app-appearance-catppuccin-light.png` | 1280 × 820 | The same page under Catppuccin |
| Appearance, Flexoki | `app-appearance-flexoki-dark.png`, `app-appearance-flexoki-light.png` | 1280 × 820 | The same page under Flexoki |
| Appearance, large text | `app-appearance-large-dark.png`, `app-appearance-large-light.png` | 1280 × 820 | The Appearance page at 17 px, the largest size: every row grown with the text, Font size at the foot with its select showing `17 px`; the sheet's list of sections beside it |
| Appearance, colour picker | `app-appearance-picker-dark.png`, `app-appearance-picker-light.png` | 1280 × 820 | The Accent picker opened from its dot over Tokyo Night, with `#3d59a1` given (drawn stepped in dark mode): the square at its hue with the ring on the colour given, the hue strip below. The picture is read as well as compared: 2.5 points in from each of the square's corners (white, its pure hue, and black twice) the colour is the model's at that place, and the ring's centre is the colour given, each within 3 of 255 |
| Settings sheet, Plugins | `app-plugins-dark.png`, `app-plugins-light.png` | 1280 × 820 | The header with Refresh and the Add plugin split button; under Project three plugins in three states (`redact-paths` opened as a card: Trust with Untrust, its hooks with their last check, what it runs, what it contains, its folder, and Uninstall beside its switch), under Global one, and under From the registry the plugins to install, from a fixed index |
| Settings sheet, Plugins, none installed | `app-plugins-empty-dark.png`, `app-plugins-empty-light.png` | 1280 × 820 | The empty line, the registry's plugins, each with Install, and the Add plugin menu open under its chevron (right edges aligned): New plugin…, Open plugins folder |
| Settings sheet, Plugins, keys | `app-plugins-keys-dark.png`, `app-plugins-keys-light.png` | 1280 × 820 | Two global plugins opened, each with a server owed a key: `lulu-exa` with its key set (`Set` under its box, Forget beside it), `lulu-tavily` with none (the `Needs key` pill on its row, and `Missing` in `err` under its box with where to get one); each opened row also has its **Asks for** line (`lulu-exa/local: EXA_API_KEY (Exa API key)`) |
| Settings sheet, Skills | `app-skills-dark.png`, `app-skills-light.png` | 1280 × 820 | The page scrolled to its Folders, the heading whole at the top, from a fixed home and project: lulu's own `~/.lulu/skills` (`missing`), `~/.claude/skills` with its switch off (`off` under its name), `~/shared-skills` (global) with `2 skills`, `.lulu/skills`, `.agents/skills` and `.codex/skills` (the profile's), `.claude/skills` (off) and `.github/skills` (project, `1 skill`), the two the user added with Remove beside their switches, then the Add folder row with its plain `Add folder…` button, and Reload |
| Settings sheet, Skills, crowded | `app-skills-crowded-dark.png`, `app-skills-crowded-light.png` | 1280 × 820 | The same with a dozen more folders added, global and project, with long paths: a path wraps at its slashes inside its row, which stays under the one before it, with its switch and Remove inside it; the page is scrolled to Reload at its foot, the first row shown whole at the top edge and the Add folder row above Reload |
| Help sheet | `app-help-dark.png`, `app-help-light.png` | 1280 × 820 | The sheet, with the search field over the sections, Keys by context with the key first on each row |
| Help sheet, search | `app-help-search-dark.png`, `app-help-search-light.png` | 1280 × 820 | `file` typed in the search field: the rows Keys, Commands and What each tool does kept, each under its section's heading |
| `@` list | `app-files-dark.png`, `app-files-light.png` | 1440 × 900 | `@clients/cli/src/tu` typed in a message: the list over the composer's top edge as the `/` list is, no filter or footer of its own, the names that start with it first, a folder among them, each with its icon, the matched letters in `accent` bold and their folder muted, the second row focused by `↓` |
| Sidebar | `app-sidebar-dark.png`, `app-sidebar-light.png` | 1440 × 900 | The design "Sessions in the sidebar" (#517, #534, §7): Needs you with a session that ended and one that waits, each naming its project; the first project's sessions in one list by last activity (the running one, the one that ended, the one in front, one being renamed in its row) with the newest six and `▸ 38 more`; the second project with its waiting session; no day heading; each project's header with the open folder before its name; no row with a glyph column or a time; the git icon at the right end of every row whose folder is a repository, `warn` in the first project's (three files changed), `ahead` in the second's (two commits ahead), `hint` in a clean worktree and `ahead` in one with commits of its own (each with its branch in its tooltip), while the sessions that wait or ended show their state's icon in its place; the running session's title with the light on three of its letters; a row under the pointer with its `…` alone in the slot's place and its menu open on Delete…; both panel toggles, the review pane's with its tooltip showing |
| Sidebar, project | `app-sidebar-workspace-dark.png`, `app-sidebar-workspace-light.png` | 1440 × 900 | The strip with the toggle, Back and Forward, the first project collapsed to its header (the closed folder, its branch, no row) and the pointer on the second project's header, which is open (the open folder): its branch replaced by `…` (the first keeps its branch) and its menu open (New session, Reveal folder, Edit project…, Archive all done, Close project) (§7) |
| Sidebar, selection | `app-sidebar-selection-dark.png`, `app-sidebar-selection-light.png` | 1440 × 900 | The Sidebar board's window with two open sessions selected (#549, §7): the one that ended and the one in front, `accent_soft` in their rows and the first also in Needs you, each project's header with its open folder, the pointer on one of them and the selection's menu open (Archive 2 sessions, Close 2 sessions, a separator, Delete 2 sessions… in `err`) |
| Sidebar, pinned | `app-sidebar-pinned-dark.png`, `app-sidebar-pinned-light.png` | 1440 × 900 | The Sidebar board's window with three sessions pinned (#539, §7): Pinned with its pin icon under Needs you, its rows in pin order, not by activity (the waiting session, which is in Needs you too, then one from behind its project's fold, then the session in front, with the `accent` bar), each naming its project in `hint` before its slot (the waiting one's state icon, the others' git icon); the three gone from their projects' lists (the first project's fold says `▸ 36 more`, the second lists its one other session); the pointer on a pinned row, its `…` in the slot's place and its menu open (Rename, Unpin, Reveal folder, Copy session id, Archive, Delete…) |
| Sidebar, archived | `app-sidebar-archived-dark.png`, `app-sidebar-archived-light.png` | 1440 × 900 | The Archived view (#536, §7), reached from the view menu at the search field: `← Back to sessions` on top, seven archived sessions of both projects by time under Today, Yesterday, Last 7 days and Older, each naming its project with an empty slot at the right (its time is the tooltip), Needs you not drawn though a session waits, and a row's menu open (Restore, Reveal folder, Copy session id, Delete…) |
| Sidebar, by time | `app-sidebar-time-dark.png`, `app-sidebar-time-light.png` | 1440 × 900 | The By time view (#537, §7), reached from the view menu at the search field: Needs you on top with a session that ended and one that waits (a mirror: both are in their day group too), no project header, Today with its newest six of eight rows and `▸ 2 more` (a session running, one done and one waiting lead because their agents did something, then the saved ones by time), then Yesterday, Last 7 days and Older, each row naming its project (`lulu-coding-agent`, in what the title's 120 px leave, cut to `…`) before its slot, with no time or state in words (they and the branch and counts are the tooltip: `2h ago · lulu/link-files · 2 commits ahead`), the git icon at the right end of every row that does not need you, as on the Sidebar board (`warn` for the first project's three changed files, `ahead` for the second's two commits and for a worktree with commits of its own, `hint` for a clean worktree), the running session's title with the light on three letters, the session in front marked, the pointer on a row (its `…` alone in the slot's place, the project's name still there), and the `+` at the search row before the view button |
| Strip | `app-strip-dark.png`, `app-strip-light.png` | 1440 × 900 | The strip with its rule and, in the sidebar's title row, the toggle with Back and Forward (both `line`: one session is open): the session's title with its menu open (Rename, Pin, Copy session id, Archive, Close, Delete…), the project's chip and the branch, then `3 files +184 −15`, the corner's Open project, Settings and Help, and the pane's toggle (§7) |
| Sidebar, narrow | `app-sidebar-narrow-dark.png`, `app-sidebar-narrow-light.png` | 900 × 900 | The states rig (two projects, a session in each state: running, waiting on you, stopped early, two done) in a window too narrow to dock the sidebar, with the floating sidebar opened from the strip's toggle over the welcome: the whole sidebar, Needs you's rows first, then the projects with their sessions, over the window's left side with its shadow, the notifications at the right (§7) |
| Sidebar, search | `app-sidebar-search-dark.png`, `app-sidebar-search-light.png` | 1440 × 900 | `state` searched: the matching sessions with the words around the match and the matched words marked on `accent_soft` |
| Markdown | `app-markdown-dark.png`, `app-markdown-light.png` | 1100 × 1000 | One answer with every element once (§9.8): h1, h2 and h3 (and an h4, drawn as h3), a paragraph that wraps around two inline code spans (one a link to a file), fenced code, a list nested three deep and a numbered one, a link, a block quote, a rule and a table |
| File viewer | `app-file-viewer-dark.png`, `app-file-viewer-light.png` | 1440 × 820 | The answer's `src/bridge.rs:81` clicked (§14): the Files tab (`Files 2`) with the toolbar (search, copy, previous and next file) and its row of sub-tabs, `lib.rs` open before and `bridge.rs` shown (each with its icon and a close button), the path as a breadcrumb (`src / bridge.rs`) with Open in editor at the right, and the code read-only in syntax colours on `surface` with line numbers, wrapped, scrolled so line 81 sits a third of the way down as the current line |
| File viewer, expanded | `app-file-viewer-expanded-dark.png`, `app-file-viewer-expanded-light.png` | 1440 × 820 | The File viewer board after Expand Side Panel: the pane in the session's place, beside the sidebar, the transcript and the composer out of sight, and Show session (an icon, its name in the tooltip) before the strip's Hide Side Panel |
| Done, with a diff | `app-done-diff-dark.png`, `app-done-diff-light.png` | 1288 × 900 | Done with the first edit's diff inline: the finished turn's work opened (`▾`, the rows behind their rule) so the diff is in view (the first design drew it in the light tokens; every board is in both themes now, and this is the one with a diff open) |
| Done, large text | `app-done-large-dark.png`, `app-done-large-light.png` | 1288 × 900 | The Done board at 17 px, the largest size: the same finished turn with its thumbnail, its folded work row, answer and footer, the rows grown with the text |
| Trace, done | `app-trace-done-dark.png`, `app-trace-done-light.png` | 1440 × 1180 | The Trace view (§16) on a session resumed from disk with a turn after it, the board as tall as the session, the timeline over it (a dashed block for the saved turn, then the second turn's block): the quiet row saying its saved turn has no record of its steps (`present::UNRECORDED`), the saved turn's frame of your message and the answer, then `Turn 2 · 2.7s · 9.8k → 142` with You, the conversation's first Prompt node (`Initial system prompt`, its tokens and `5 tools`), the request (its text cut with `…`, its tokens in `muted`, `2.7s` at its right end, after the thought mark: `sparkles` and how long it thought) and Done, joined by edges at their ports, each frame's title inside it at its top left; the switch on Trace in the strip, and `Fit turn` and the zoom control on Near in one row at the top right |
| Trace, fan | `app-trace-fan-dark.png`, `app-trace-fan-light.png` | 1100 × 900 | A request that wrote no text, `Called 3 tools`, whose reply made three calls side by side, centred on the spine (Read with its path cut from the left, Search, Run, each with its kind's tile), the run's wait of `3.1s` on the edge into it, the next request joining the three, and the run chosen: its border and ports in its kind's colour, the edges touching it brighter, and its caption beside it; the plane's `Search nodes` field at its top left, as on every Trace board |
| Trace, crowded | `app-trace-crowded-dark.png`, `app-trace-crowded-light.png` | 1440 × 900 | One long turn: six reads folded into `Read · 6 files` on the spine, a slow hook as a quiet chip aside that row, two edits with long paths cut from the left, their file names whole, and a run that failed (the circled cross at its right end, the `err` edge down its left side, `exit 101`), the plane opened on the turn's top with its foot under the composer; one turn, so the timeline over it is a ghost (dimmed, no window) |
| Trace, running | `app-trace-running-dark.png`, `app-trace-running-light.png` | 1440 × 900 | A turn that runs: `Turn 1 · running`, a read done and a run going on beside it, the ring at the run's right end, the `accent` edge down its left side and the dashed `accent` edge into it; under the plane the live line, as under the transcript |
| Trace, switch | `app-trace-switch-dark.png`, `app-trace-switch-light.png` | 1440 × 900 | A finished turn on the chat: the strip's switch with Chat in use (on `raised`, its icon in `accent`) and the pointer on Trace, its tooltip `Trace`, the name alone (§7) |
| Trace, Mid | `app-trace-mid-dark.png`, `app-trace-mid-light.png` | 1440 × 900 | The zoom control's `−` and then Fit on a turn of each shape Mid is for: every node a chip of its tile and its word, a fan of three side by side, the wait on the edge into the run the glyph alone, six reads one `Read` chip, the run that failed with its `err` edge, the whole turn in the middle of the view and the control saying `Mid` |
| Trace, Far | `app-trace-far-dark.png`, `app-trace-far-light.png` | 1440 × 940 | The keys `-` twice on a session of a saved turn, two that ended and one that runs: the quiet row, then each turn a block of four lanes, the saved one a mark and one bar, a request's two tones, a failed run's bar in `err`, the running run's in `accent`, and the third turn chosen with a click, its border `accent` (the click opened the turn's facts in the pane, and `esc` closed it again) |
| Trace, Follow | `app-trace-follow-dark.png`, `app-trace-follow-light.png` | 1440 × 900 | A turn that runs with the plane moved up to the session's top, away from the newest node: the `Follow` chip at the plane's foot, and the timeline at the top with its window over the saved turn's foot and the second turn, whose name is in `text`, and the fourth's name, running, in `accent` |
| Trace, Mid large | `app-trace-mid-large-dark.png`, `app-trace-mid-large-light.png` | 1440 × 900 | The Mid board at the largest text size (17 px): every chip 34 px high, its tile and its word whole in its nine letters of width, the fan, the wait's glyph and the fold as at the default size |
| Trace, call | `app-trace-call-dark.png`, `app-trace-call-light.png` | 1440 × 900 | The fan's run chosen with a click at full width: the pane beside the plane on its step, the run whole in the narrowed plane, and over the step its Details, `Done`, when it started by the clock, `40ms`, `Waited on you 3.1s, allowed` in `warn` and `Request 1` (§14) |
| Trace, request | `app-trace-request-dark.png`, `app-trace-request-light.png` | 1440 × 1080 | The request that wrote no text chosen: its page in the Steps tab, `Model Called 3 tools` and `3 of 10 · turn 1` on the rule, its facts two to a row (the model on a row of its own, `Answered`, when it started, `1.9s`, its tokens in and out, `72%` read from the cache, its first token, its thought, `Tool calls`), then `Sent with this request` (its system prompt, tools and context each `changed here` in `chip_paste`, its reasoning, max tokens, tool choice and the memory's block at its end), its Reply and Context for this request tabs on Reply, and `Calls it made`, a row a call with its tile, word, title and size |
| Trace, end | `app-trace-end-dark.png`, `app-trace-end-light.png` | 1440 × 900 | The end chosen: the turn's page, its facts (`Done`, when it started, `6.4s`, its tokens, `2` requests, `3` calls) and `Where the time went`, a bar for the model, the tools and waiting on you, each its share and its time |
| Trace, caption on a request | `app-trace-caption-request-dark.png`, `app-trace-caption-request-light.png` | 1440 × 900 | The pointer at rest on the first request for 350 ms: its caption to its right, the `Model` tile and word, `Called 3 tools` whole, then `Took 1.9s`, `Tokens 12k → 96`, `Cache read 72%`, `Thought 1.5s` |
| Trace, caption on a call | `app-trace-caption-call-dark.png`, `app-trace-caption-call-light.png` | 1440 × 900 | The pointer at rest on the run, the last of the fan, with no room on its right: its caption to its left, `Done`, `40ms` and `Waited on you 3.1s, allowed` in `warn` |
| Trace, caption at Mid | `app-trace-caption-mid-dark.png`, `app-trace-caption-mid-light.png` | 1440 × 900 | The Mid board with the pointer at rest on the fold's chip: the caption names what the chip does not, `6 files`, with `Done`, `60ms` and `6` calls |
| Trace, walk | `app-trace-walk-dark.png`, `app-trace-walk-light.png` | 1440 × 1080 | Your message chosen with a click, then the pane's next twice, through the first request's Prompt node: the first request's page in the pane, `3 of 10 · turn 1` on its rule, `Sent with this request` under its facts and its Reply and Context for this request tabs, and the same request's card chosen on the plane, its border and ports in its kind's colour (§14, §16) |
| Trace, thought | `app-trace-thought-dark.png`, `app-trace-thought-light.png` | 1440 × 900 | The first request of the fan session chosen, its card marked with the `sparkles` glyph in `ahead` and how long it thought, no thought card under it, its page in the pane on the Thinking tab (Reply, Thinking, Context for this request) with the thought whole |
| Trace, initial prompt | `app-trace-prompt-dark.png`, `app-trace-prompt-light.png` | 1440 × 900 | A short turn with the conversation's first Prompt node chosen: its card on the spine between your message and the request, the `file-sliders` tile in `chip_paste`, `Initial system prompt` with its tokens and `5 tools`; its page with its facts and three tabs (no Diff), on System prompt whole |
| Trace, prompt diff | `app-trace-prompt-diff-dark.png`, `app-trace-prompt-diff-light.png` | 1440 × 900 | A second turn whose request was sent another model's system prompt and no web search: its Prompt node chosen, `System prompt and tools updated · 1 line · −1 tool`, the pane on its Diff, the system prompt's changed line and the tools a line each, the web search removed |
| Trace, prompt tools | `app-trace-prompt-tools-dark.png`, `app-trace-prompt-tools-light.png` | 1440 × 900 | The same node on its Tools view: each tool folded to its chevron, its name in bold and the first line of its description in `muted` |
| Trace, nudge | `app-trace-nudge-dark.png`, `app-trace-nudge-light.png` | 1440 × 900 | A reply that announced a read and made no call: `Lulu asked again · Announced an action, made no call` chosen on the spine between that request and the one that read, the `reply` tile in `accent`; its page `4 of 8 · turn 1`, its facts (why, sent as a message to the model, after request 1, when) and what lulu sent the model, whole |
| Trace, settings | `app-trace-settings-dark.png`, `app-trace-settings-light.png` | 1440 × 900 | Two turns, and between them the model switched and the web search tool turned off: `Model changed · deepseek-flash → nemotron-3.5-lightning` and `Tool removed · web_search` after the first turn's end inside its frame, joined to nothing, the `sliders-vertical` tiles in `chip_paste`; the model change chosen, its page saying was and is (each with its provider), that it applies from the next turn, and when |
| Trace, tools added | `app-trace-tools-added-dark.png`, `app-trace-tools-added-light.png` | 1440 × 900 | A plugin's MCP server added 32 tools after the first turn: the change's card titled `lulu-chrome · 32 tools`, chosen, its page in the pane with Details (`Applies from`, when) and `Added 32 tools · lulu-chrome`, the shared prefix in a pill and the first eight tools after a `…`, then `Show all 32`; each section header with its chevron and copy button |
| Trace, shed | `app-trace-shed-dark.png`, `app-trace-shed-light.png` | 1440 × 900 | A turn whose third request was shed of two old tool results: the `Shed 2 old t…` chip aside that request's row, chosen; its page saying 2 old tool results, 6.1k tokens freed, why, and the two runs it cut by their labels |
| Trace, facts narrow | `app-trace-facts-narrow-dark.png`, `app-trace-facts-narrow-light.png` | 1440 × 900 | A request to a model whose id is `mlx-community/Qwen3-30B-A3B-4bit`, its page in a 320 px pane at the largest text size (17 px): its facts one to a row, the name column as wide as its longest name, every other value whole, and the id, one word wider than the row, broken where it must be (here at its `/`), inside the pane; above them the four tabs share the row with their labels whole and no counts, the tight spacing (§7), the Terminal tab in view |
| Trace, recorded | `app-trace-recorded-dark.png`, `app-trace-recorded-light.png` | 1440 × 1560 | A session an earlier launch saved, opened as the sidebar opens it, on the Trace view: its first turn, saved before the record was kept, a frame of your message and the answer under the quiet row saying `present::UNRECORDED`, over it alone; its second drawn whole from its record as it ran, the Shed board's turn with its `Shed 2 old t…` chip aside its request's row (§13, §16) |
| Chat, recorded | `app-chat-recorded-dark.png`, `app-chat-recorded-light.png` | 1440 × 1000 | The same session in the conversation: the quiet row before the first turn, which kept no steps and so has no work row; the recorded turn, the last, on its two `Run` step rows with their times, its answer and its footer, as a turn this launch ran is: two rows of work are under the three that fold, so they stay rows (§13, §15) |
| Trace, timeline | `app-trace-timeline-dark.png`, `app-trace-timeline-light.png` | 1440 × 900 | Five turns on the plane (two done, one failed, one done, one running) and no turn rail: the timeline across the top, its three lanes named at the left, each turn a block as wide as its share of the time (the third, short, its number alone), the second turn's failed run a bar in `err`, the running fifth's call in `accent` and its name in `accent`, and the window over the fifth turn, where the plane opens (§16) |
| Trace, span | `app-trace-span-dark.png`, `app-trace-span-light.png` | 1440 × 900 | The same session with the first three turns marked as a span on the timeline: the band in `accent_soft` edged in `accent`, its totals and `×` over it in the row of names, the plane brought to Far with the span in view and the window on it, the second turn's first model call chosen (its ring on the timeline, the pane open beside the plane), and the pointer's line over the fifth turn (§16) |
| Turn rail, caption | `app-rail-caption-dark.png`, `app-rail-caption-light.png` | 1440 × 900 | The same session on the conversation with the pointer on the third dot: the dots as at rest (all 6 px, nothing behind them, the third in `err` as it failed), and to its left the short caption card level with the dot: your message in `text` (up to two lines, cut with `…`) over `3 of 5` at the left in `muted` and `failed` in `err` at the right (§7) |
| Turn rail, Chat | `app-rail-chat-dark.png`, `app-rail-chat-light.png` | 1440 × 900 | The same session on the conversation: the rail in the same place, left of the list's scrollbar, the list at its end with the last turn on screen and the turn at the view's middle current: a column of 6 px dots 12 px apart on the column's own colour, no ground (§7, §15) |
| Turn rail, long | `app-rail-long-dark.png`, `app-rail-long-light.png` | 1440 × 900 | A hundred and forty short turns on the conversation after a press went to the seventy-first, its first row at the list's top: a window of forty-one dots 8 px apart (the floor) round it, the current one in the window's middle, both ends fading over three dots, the turns on screen under it in `muted` (§7) |
| Running line, running | `app-line-running-dark.png`, `app-line-running-light.png` | 1100 × 900 | A turn reading on a held clock: the running line still, full width over the centre column along the strip's rule, 2 px of one colour (`accent` mixed at 45 % onto `bg`); the sidebar's rule plain |
| Running line, waiting | `app-line-waiting-dark.png`, `app-line-waiting-light.png` | 1440 × 900 | A question on an edit with the pane open beside the column: the line full width in `warn` from the sidebar's edge to the pane's, the pane's rule plain |
| Running line, failed | `app-line-failed-dark.png`, `app-line-failed-light.png` | 1100 × 900 | A turn that failed, under Trace: the line full width in `err`, as it shows for 5 s |

The stills the suite writes to `target/screenshots/` without comparing them are
for review, each in dark and light (`-dark`, `-light`): the commit dialog
(`app-commit-dialog-*`), the Settings sheet's other sections
(`app-settings-<section>-*`), the Settings search (`app-settings-search-*`,
the rows found in place of the sections, beside whichever page is up) and a setting gone to
(`app-settings-landing-sound-*`, a switch marked; `app-settings-landing-box-*`, a box far down a long page,
scrolled to and with the keyboard), Help's
Commands, tools and About (`app-help-tools-*`, `app-help-about-*`), the composer with attachments
(`app-composer-attachments-*`), the Done board's image opened in the pane (`app-image-pane-*`), the turn of the first start (`app-turn-*`) and
the 2,000-step session (`app-2000-steps-*`); and `app-live-turn.png`, the turn
of a real agent against a loopback fake model, in dark only, because that test
chooses the Lulu home, which a process does once. Beside them the suite checks, with no
picture: that the theme's roles agree (§4), the icons (§5), that `auto` follows
the system, and the flows each section of this file describes.

Partial runs, `cargo test -p lulu-app --test screenshots -- settings`, `-- sessions`, `-- archive`,
`-- selection`, `-- switchers` (the tray's provider, model and effort menus),
`-- walk` (the Trace view's walk and one selection, with no board) and
`-- live`, run one window's checks and compare the boards they render.

## 12. What the window adds, and what it does not

Added: several sessions and projects at once with live state,
notifications and a dock badge; folded work; the review pane with Changes,
revert, open in editor and commit; menus from the tray; the context
meter's card; Settings and Help as windows; thumbnails and drag and drop in the
composer, and thumbnails of a sent message's images in its turn; links on paths and hover actions; buttons on problems and cards;
session search; an editable queue; the welcome with its setup row and chips from the project; Back and
Forward along the sessions that were in front; the Trace view, a plane of what
ran (§16), drawn from the SDK's trace, which the TUI and ACP could draw too.

Not added: a second design. No rule, setting or word exists only in the app:
every setting is the SDK's and reachable from the TUI, and the words are the
same. What only a window can do is the list above: several sessions at once
with their notifications, the review pane's Changes with Revert and Commit,
links, hover and drag and drop. No toolbar, no icons where a glyph has a meaning, no badges in the
transcript; the window's corner holds its two panel toggles and its two doors
(Settings, Help) as icons with tooltips (Open project is the sidebar's,
beside the list it adds to), the title row holds the sidebar's toggle with
Back and Forward, and nothing else is ever added to either
of them (no "what's new", no `…` menu, no mark); no hover-only controls, no modal dialogs beyond the platform's
own (a file chooser, the commit message).

Taken away, because a window does not need them: the welcome banner, its
version, tagline and facts (the mark above the setup row stays; About and the
sidebar say the rest), the status
line, the hint row, a header (it only repeated the sidebar), the sheet that
replaces the screen, chips as the only face of an attachment.

## 13. Sessions

A session is the memory capability's, as in every frontend (one owner); the
app adds nothing to what is saved, and shows a saved session's turns as they
ran where the session's record of them holds them, else as your messages and
the answers (`sessions.md`; how a replay draws them is under Search, below).
What the app adds is running several at once:

- Each session is its own agent on the bridge's runtime, with its own
  state, queue, pane and composer text; switching sessions switches all of
  it and loses nothing.
- A project is a folder and any others it names; the sidebar groups sessions by its primary; `⌘O` opens
  another, through the project dialog (§9.20). The session in front sets the folder its tools, shell and branch use.
- A session's state in the sidebar is the agent's: a light across its title
  while a turn runs, `⊘` while an approval or a question waits, `▲` after a
  turn stopped early, `✓` for a turn finished since you last looked, else (and
  while a turn runs) the git icon of its folder; the state's words, or when it
  was last used, with the branch and what is changed, are the row's tooltip.
- A question in a session that is not in front posts a notification
  (§6) whose Allow once and Deny answer it there, through the permission
  capability, and whose Open session switches to it. Nothing is answered
  for you.
- Search (`⇧⌘F`) runs over titles and transcripts of every project and
  opens the match's session at the turn.
- A session can be put away (Archive, §7): the memory capability's mark, out of
  the lists, kept, found by search and brought back by Restore or by opening it.
- A session can be pinned (Pin, §7): the memory capability's pin, kept in pin
  order. A pinned session moves to the sidebar's Pinned section under Needs
  you, naming its project, and leaves its project's list until it is
  unpinned; archiving a session unpins it.
- A session can run in a worktree of its own (§7): `⌥⌘N` makes
  `<workspace>/.lulu/worktrees/<name>` on `lulu/<name>` and starts the session
  there. It is listed under its project, with its branch on the row, and
  leaving it asks only when files are not committed.

### How sessions and projects are built

Where several sessions and projects differ from the first design, and why:

- **One agent per open session** (`fleet.rs`). An `agent::Agent` runs one turn
  at a time (the ops that arrive during one wait), so two sessions run at once
  only if each has an agent. The window starts one when a session is opened
  (new, clicked in the sidebar, found by search, picked up), on the bridge's
  runtime, and they all stop when the app quits. A session is still the memory
  capability's: ids, transcripts and paths have the owner they always had and
  the app saves nothing. Each agent has a memory capability of its own over the
  one store: it holds the writer lock of the session its agent writes
  ([sessions.md](sessions.md#one-agent-writes-a-session)) and lets go of the
  others when its agent moves on, so a shared instance would let one agent
  let go of another's; the locks are OS locks on files in the store, so the
  instances agree, and a session one agent holds is open to no other (the
  window says `present::session_open_elsewhere`). The window lists, searches
  and loads through another, which takes no writer lock.
  Each gets an io capability rooted in the folder of its session
  (`LocalIo::with_workspace`), which is how a second project's tools, shell and
  git branch are that folder's (and a session in a worktree's: `Fleet::start`
  takes the worktree's folder, while the session is listed under the project
  it was made from, `views/shell/trees.rs`), and an MCP capability of its own for each
  folder (a server has one list of roots, set by whichever agent bound the
  capability last, so one for all would hand a folder's servers another's
  folder; a stdio server also starts in the first of those folders, not in the
  folder the process runs in, and a folder that is gone fails the start and
  says so); the sessions of a folder share theirs, and the Settings sheet drives
  the first folder's (a change to the server list reaches another folder's
  capability when its agents rebuild). Beside each folder's MCP capability is
  a plugins capability the folder's sessions share too (`Fleet::plugins_for`):
  it hands the MCP capability the plugins' servers, a guarded one naming its
  egress proxy, so one per agent would make each session's rebuild restart
  the plugin servers of the folder, a browser plugin's Chrome among them. An
  agent that is being started is counted: asking again for the same saved session (a double
  click, `⌘N` twice, a saved session opened twice and a search hit) starts nothing, and the session
  is the new agent's from the moment it is adopted, before its turns are read.
- **Closing a session or a project** (`views/shell/closing.rs`,
  `Fleet::close`). `⌘W` (once the palette, the meter's card, a popover and the
  pane have nothing open), Close in a session's row menu (`…` or a right click,
  #517), or File › Close closes a session; `⇧⌘W`, Close project in a
  project header's menu (#519) or File › Close project closes a project and every session open in
  it. A turn running or a question waiting asks first, on a card centred in the
  window on a scrim, the overlay of §9.12 (the Close ask board: a press on the
  scrim keeps, as `esc` does; `⌘W` again or its button closes; `⏎`, which is the
  composer's own key, `esc` or Keep open leave everything as it was, so a send
  typed past the card never closes anything; `⇧⌘W` with a session's ask up asks
  about its project instead; the card says what else is dropped, the messages
  queued behind the turn, the draft, a revert or a commit held for the
  turn's end (none of them is sent or run; nothing was touched on disk) and a
  shell running in the session's Terminal tab (§14: hung up, and what it runs
  with it), and a project's card counts what runs and waits); nothing asks of a
  session that is doing nothing, except one whose Terminal tab has a shell
  running, which asks with a line of its own (`A shell is running in its Terminal
  tab; closing hangs it up.`; any shell that has not ended, at its prompt or
  not: which job it runs is not known). Closing stops the session's
  agent without the agent's own shutdown, which would tear down every capability
  in its bundle, the shared MCP and plugins among them: its turn is cancelled
  and waited for (five seconds at most), its loop is ended where it stands, and
  only what the agent owns alone, its memory capability's writer locks, is
  let go. The other sessions run on; a waiting
  question is not answered for you, its turn is stopped. The session stays the
  memory capability's, saved as it was and listed in its project: the sidebar
  reads the projects again once the agents have stopped, since the cancelled
  turn is saved while they do. Quitting waits for a close in progress, so the
  save and the letting go of its locks are not cut off. A start that was on
  its way into a project when it closed does not bring it back (its agent is
  stopped), and a project's config, MCP and plugins capabilities are
  forgotten only when no agent of the folder is running or starting, so reopening it while
  its sessions settle loses neither. A project
  closed leaves the sidebar, its sessions leave the window, its MCP servers and
  egress proxy stop (the first folder's are the Settings sheet's and stay), and
  `app-state.json` forgets it with the next write. The window is never left with no session
  while it has a project: closing the last open session starts an empty one
  in its project, and the nearest session of the project comes to the front
  when the one in front closes. `⌘W` on the only session, when it has said
  nothing, closes the window as it did; closing the last project leaves the
  window saying `No project is open` with `⌘O`. With nothing left to hold
  the keyboard the shell takes it (an empty element of its own, so a press
  never moves the keyboard there), and `⌘O` and the corner's Open project
  still reach it, and put up the project dialog with no chooser (§9.20); a second `⌘O` asks the dialog for its folder chooser, and while that is up does nothing. The app's
  own acts work there too: `⌘,`, `⌘Q`, `⌘W` and the menu bar's Settings, Help
  and About. The shell, with no session in front to give an act to, lets it
  go on to the app's handler (`views::on_app_action`), which quits, closes the
  window or opens the sheet.
- **Each session is a `Workspace` entity** with its own agent, conversation,
  transcript list, pane (and its width), composer text, queue, popovers, facts
  and question, so switching loses nothing and a turn goes on behind. `Shell`
  (`views/shell.rs`) is the window's root: it draws the sidebar and the
  session in front, lists each project's saved sessions and branch, and
  watches every session. The Settings sheet acts on the session in front; a
  saved config is handed to every other agent too (`AgentOp::RefreshConfig`, so
  it rebuilds when idle, never under a turn) and a session's tray follows it
  when it comes to the front.
- **The folder** the first session works in is the one the app was started in,
  unless that is `/` (what the Finder starts an app in): then the project it
  was last left on, else the home folder. The config an agent runs on is the
  user's file with the project config of its own folder over it, read from that
  folder (`agent::project_config::read_folder`, which `Fleet::start` calls for
  every folder but the first, whose config is read at boot): a cloned
  repository's `instructions` are added to the prompt as project content and
  must not follow a session into another repository, so a folder never has
  another's. What a folder's project config may not set (telemetry, a program,
  an address, a credential, a permission, a slot's backend) is ignored and said
  in the TUI's words (tui.md §9.9) as notices on the folder's first session,
  once for each time the project is opened (a start that fails does not use
  them up; the launch folder's are given again when its project is closed and
  reopened). One notice is not once a folder: a session whose sandbox is on and
  refuses every command (`agent::commands::sandbox::start_notice`,
  [sandbox.md](sandbox.md)) says why, with the fix, as it starts, for the launch
  folder (`boot`) and for each session `Fleet::start` opens. A config saved in Settings is
  handed to every agent with the renames, each for its own folder (the user's
  file with that folder's project config over it, never the first folder's) and
  session, and the tray of a session follows its agent's answer.
- **State beside a session's name** is the agent's: `running` (the light on its
  title, §7) while a turn runs; `⊘` and `waiting on you` while a question waits; `▲` and `stopped
  early` while the last turn ended in a problem (until the next turn); `✓` and
  `done` for a turn that ended while you were not looking (until you look: the
  session in front with the window in front); else when it was last used. The
  three that need you take the row's slot; any other state leaves it to the git
  icon of the session's folder (`Shell::git`, below). A
  session not saved yet is as new as it was opened, so it is first in its
  project, named by its first message. A project lists its sessions by last
  activity (`directory::entries`): the newer of the save time (`SessionRow::at`)
  and the agent's last event (`Workspace::active_at`, set when a turn starts
  or a question arrives, from `Clock::stamp`, which a held clock puts after
  every saved time, so a scripted window's ties keep the order the memory
  capability lists them in); `directory::needs_you` mirrors the rows that wait
  (`State::needs_you`), `directory::listing` folds a project's list after
  `SHOWN`, six, and `Group::show_all` is the open fold, kept in memory only. `Group::archived`
  holds the project's archived sessions, read from `agent::sessions::listed`
  while the Archived view is shown. Reads of the lists are not ordered on the
  bridge, so each is stamped when it is issued and a change (an archive, a
  restore, a delete) makes every read issued before it out of date
  (`directory::Fence`: its result is dropped); a session being changed,
  `Shell::moving`, is left out of a list read meanwhile, so no row comes back
  for a frame; `directory::archived` is the
  Archived view's list by time (`directory::View` says which view the column
  shows, `directory::GroupBy` how the sessions are grouped, the part of it that
  is kept), `directory::by_time` the By time view's day groups
  (`directory::Day`, folded at six each, `Shell::unfolded_days` the open ones;
  it takes the clock's now and zone, which a held clock fixes at
  `clock::STILL_NOW`, so a board's days do not move)
  and `directory::archivable` the sessions Archive all done takes.
  `views/shell/recent.rs` keeps the order the open sessions were last in front
  and `⌃⇥`'s cycle and draws its chooser.
  `history.rs` is the pure history (entries, cursor, cap, forgetting) and
  `views/shell/history.rs` is Back and Forward on the shell.
  `views/shell/archiving.rs` is Archive, Restore, Archive all done and the view:
  the SDK's `archive` and `archive_current` say every outcome, the app closes
  the open session first (the agent is stopped before the mark is set, as
  Delete does) and reads the lists again.
- **A session's row** (`views/shell/rows.rs`, `views/sidebar.rs`, #517) is the
  same for an open session and a saved one. Its menu is a `Shell` state (the
  row it is for, where it opens, the item the keyboard is on) drawn over the
  window; its keys are taken while it is up. Rename is a field in the row
  (`InputState`), saved with `agent::title::set` over the memory capability
  (the row says it at once, the lists are read again after) and left with `esc`
  or by leaving the field; the keyboard goes back to the row, each of which has
  a focus handle (kept by session id) and is a tab stop (`⇥` and `↓` from the
  search field enter them: its field's indent and move-down actions are taken
  first), so `F2` on it renames, `⌘⌫` asks to delete and `⌘.` opens its menu,
  which hangs from the row's `…` (the sidebar records each row's bounds while
  it draws). Delete asks on the Close ask's card (`Closing::Delete`), refuses with
  `present::session_in_use` while the session's turn runs or waits, stops an
  open session's agent first, and then calls `delete_session`; a close key
  never answers it. The pointer on a row is `Shell::hovered_row`, not a hover
  style: the actions replace the slot's content by being drawn instead of it. A key that
  reaches the window from a sidebar row (`⌘W`) is handed to the session after
  the window's update ends.
- **`⌘1…9`** is the nth row the projects' groups draw, in order across
  projects (never Needs you's mirror, and not a row a fold or a collapse hides), and
  opens the session if it is only saved. **`⌘N`** is a session in the project
  of the one in front (the empty one already there if there is one); **`⌥⌘N`**
  makes it a worktree's, never reusing an empty one. **`⌘O`**
  is the platform's folder chooser; the folder joins the sidebar with a session
  in it.
- **Search** (`⇧⌘F`, `/resume`) is the field at the top of the sidebar: titles
  match at once, transcripts through the memory capability's search 150 ms
  after the typing pauses (every match is asked for, and those of the open
  projects kept: the best twenty of all of them may be in closed folders), both
  limited to sessions of the open projects (the palette's Sessions group stays
  across all of them). Folders are resolved once, when a project or a hit is
  read (off the window's thread), never while drawing. `enter` or a click
  opens the match; a transcript match opens at the first turn whose message or
  answer holds the words, or that shows a `!cmd` run whose command or output
  does (the turn before the message that carried it), its work open and
  scrolled to. A session opened from
  disk is replayed from what is saved: each turn from the session's record of
  what it did, matched by its run, where the record holds it
  (`Transcript::replay_recorded`, `sessions.md`), else as your message and the
  answer (the journal is not drawn from, `sessions.md`, which says why). A
  `!cmd` saved into a message is not in its bubble: the bubble holds the
  words typed, and the run is the step row it was live, kept after the turn
  before and above the message that carried it (a run saved into the first
  message leads the conversation as a turn of its own, as it did live); the
  reader is `agent::turn::saved`, and the app's `saved_turns` only adds the
  pictures. A
  recorded turn is in the state a live turn ends in: its work, folded, reads
  `3 steps · +4 −2 · 8.1s` and opens into its step rows, the Trace view
  draws its nodes, and its times of day are real. Where the record did not keep a text,
  a call's arguments or the rest of its output, the step's page says so
  (`present::TEXT_NOT_KEPT`, `ARGS_NOT_KEPT`, `OUTPUT_NOT_KEPT`, or where the
  whole output was saved). A turn with no record is the reducer's
  `Transcript::replay_saved` (`TurnView::saved`): folded, its right-hand cell
  is empty where a live one reads its steps (it has no steps, lines or time,
  and a count of nothing would read as a turn that did nothing). The notice
  `Saved without a record of the steps: only what you said and what lulu
  answered.` (`present::UNRECORDED`) is said once, as a row before
  each run of such turns (`Place::Saved`), not in each turn. Its Changes still
  come from the io record.
- **Notifications.** A question or a finished turn in a session that is not in
  front (or with the window behind) is announced: while the window is in front as
  a card at its top right, as the first design draws it; while it is behind as the
  system's notification (gpui's, with the same buttons; it asks macOS for the
  permission inside its first post and drops that post, so the app asks by
  itself beforehand: at launch, with `app.notifications` on, when the switch
  is turned on and from Settings' **Ask macOS**, never on a focus, §10). Outside an app bundle
  (`just bundle` makes one, `CONTRIBUTING.md`) the system declines to deliver, so
  a build run with `cargo run` shows nothing while the window is behind; when it comes back, the questions still waiting
  and the turns that finished unseen are cards again. A question asked while its
  session was in front is announced once the session is left or the window goes
  behind (it was not before: nobody had been told). Allow once and Deny answer the question in that session's agent
  through the permission capability's op (a deny stops its turn), and only the
  question the notification was about: a press on a notice whose question has
  moved on answers nothing, nor does a press on one an earlier launch left (its tag
  carries the launch's mark). Open session switches. A notice is taken back when
  its question is over, the session comes to the front, or the app quits. The dock badge counts
  the sessions waiting on you. `app.notifications` off posts nothing; `app.sound`
  on plays the system's alert (`afplay` on macOS, §13 "Platforms" for the others)
  with each; the badge does not depend on either. The finished-turn card goes by itself after eight seconds.
- **The empty session** draws as the welcome (§9.16) when a session has no turn
  and nothing runs, waits or is open at its side. What its chips offer is read
  once the project's saved sessions have been listed (those the sidebar lists:
  an archived session is never offered), so it is there in the first session
  and after `⌘O`: one chip, a review of the files the last session changed
  (read from the io capability's saved record,
  `capability_io::recorded_paths`: no agent is loaded for it), and none when it
  changed nothing. One click sends the message, which the words of the chip and the model's prompt both
  say. The composer is in the middle of the column with the setup row over it
  and the chip under it, and at the bottom in every other state, so the first
  send moves it down (`views/mod.rs` builds the centre column, `views/empty.rs`
  the block; the Empty board compares the composer's place before and after
  the send); the chip is a keyboard of its own. The setup row's choices
  (`views/setup.rs`) are asked of the shell once the session's update is over
  (it updates the sessions, this one among them): `Shell::move_empty` starts
  the session that replaces it (`begin_session` or `begin_tree_session`, what
  the new session takes along kept under the marker of the agent on its way: a
  start that fails, or whose project was closed meanwhile, takes nothing and
  leaves the empty session where it is), sets the text in it once it is in
  front and closes the one left behind if it is still empty and has saved
  nothing.
- **Kept between launches** (`window_state.rs`): the window's size, the review
  pane's width (its left edge is dragged, 320 to 760 px), whether it is open
  and its tab (the front session's; the first session of the next launch gets
  them back, a session opened later starts closed), whether the sidebar is
  shown and its width (`sidebar_width`, as its edge was left; the default is
  not written, a width that is not a number or not above 0 is dropped and one
  outside 200 to 420 px is brought inside), the projects and how the sidebar groups the
  sessions (`group_by`: `workspace` or `time`; the default is not written, an
  unknown value reads as it), and which projects are collapsed (`collapsed`, the
  paths of the collapsed ones, read leniently like `group_by`; an empty list is not written), in
  `app-state.json` in the Lulu home, written off the window's thread 400 ms
  after a change (the sessions' content, and how they are listed, is the memory
  capability's and none of it is in the file: an `order` or `show_all` that an
  earlier build wrote is read and dropped at the next write; the Archived view
  is the window's alone and is not kept, and the column goes back to the
  grouping that is).
- **The sidebar** (`views/sidebar.rs`) draws `Shell::sidebar`: Needs you
  (`directory::needs_you`, a mirror: its rows are keyed `needs-…` and have ids
  of their own, `needs-session` and the like, so the row in the project keeps
  the plain ones and `⌘1…9` and the row numbers count the projects' rows
  only), then each project's list (`directory::entries` and `listing`: one
  list by last activity, the newest six unless `Group::show_all`); it has the
  row's menu, rename and delete (§13) and the panel toggles, names a
  worktree's branch, shows each folder's git state, floats over the window where it does not
  dock (`shell::docks_in`, read from the window's width each time it is
  drawn) and marks a search's words (§7).
  `views/shell/arranging.rs` holds the project moves (`move_workspace` moves
  the open sessions' places with it; an agent on its way is named by its folder
  and how many times it was closed, never its place). A session's tick
  (`Workspace::tick`) is read by its own transcript and pane, and by `Shell::changed`
  for the light on a running title (`glint`): the shell keeps for each open
  session the head of the light (`Slot::glow`, `None` at rest and while no turn
  runs, a question waits, the clock is held or the title is empty) and draws
  the sidebar only when that changes, and only while the sidebar is drawn (not
  hidden or closed). A sweep over a nineteen-letter title is a draw for each
  of about twenty steps, then none for the forty ticks of rest, so a background
  session's tick draws nothing else outside its own window and nothing at all
  while it rests. `Workspace::light` is the tick the sidebar reads: none on a
  held clock, unless a scripted window holds one (`hold_light`, for the board).
  The session in front
  is drawn from a cache (`Entity::cached`), so that a notice to the shell draws
  the sidebar and not the transcript, the composer and the pane again; the
  shell tells the session when what it hands it changes (the welcome's setup, the width of what sits left of it:
  `Workspace::sidebar_width`, the docked sidebar's width, 0 where it is
  hidden or floats, which the composer's rows, the
  tray's compact widths and the pane's drag limit all subtract).
- **The git state of a row** (`views/shell/git.rs`, `agent::worktree::status`).
  A row shows the state of the folder its session works in: its worktree's, else
  its project's (`directory::entries` looks it up in `Shell::git`, a map from
  folder to `Status`, and puts it on `Entry::git`; Needs you's and By time's
  mirrors are clones of the row, so they carry it). The read is in the SDK, where
  `git` is already run for worktrees: one `git status --porcelain=v2 --branch`
  gives the branch, the changed files (untracked ones too) and, when the branch has
  an upstream, `branch.ab`; a branch with none costs one `git branch
  --show-current` in the workspace and one `git rev-list --count
  refs/heads/<project's branch>..HEAD`, and is measured against the project's
  own branch, and the project's own branch with no upstream is 0. It runs
  offline, takes no repository lock (`GIT_OPTIONAL_LOCKS=0`), and is a blocking
  call the shell makes with `spawn_blocking` on the bridge's runtime, never on the
  window's thread and never while drawing. Each `git` is stopped after five
  seconds (`agent::worktree::status` says an error for that, and `None` for a
  folder that is gone or not a repository): a read that did not answer keeps the
  folder's last state, one that said no repository removes it. A folder is never
  read twice at once (a read asked for while one runs is run again when it
  lands), and no more than three are read together. The shell is notified only
  when a folder's state is not what it was, and a folder the sidebar no longer
  lists is not given one. A folder is read when a session opens (launch
  included), when the window comes to the front, when a turn starts or ends in a
  session of it, after a commit from the review pane (found by which session
  committed, not by its folder's spelling), when a list of saved sessions lands
  (or comes back from Archived) with a worktree not read yet, and every 20 s
  while the window is in front. A scripted window reads nothing: a test gives a folder its
  state with `Shell::set_git`.
- Tests: `tests/screenshots/sessions.rs` draws the two boards and walks the
  states, `⌘1…9`, the cards and the system notices with a stand-in agent, and, in
  the live test, runs two sessions in two projects at once on real agents
  against a loopback fake model, answers a question from the other session's
  card (the file is written in that project only), opens a session found by
  search at its turn and reads back what the window kept.
  `tests/screenshots/closing.rs` draws the Close ask board, walks the asks on
  scripted sessions and, in the live test, closes a session mid-turn on a real
  agent (it asks, `⏎` and `esc` keep, then it closes and the agent stops while the
  others still answer; the session is listed again and opens; a start on its way
  into a closed project does not bring it back), closes a project and checks `app-state.json`, and
  opens a project whose own `.lulu/config.yaml` chooses the model (the
  request names it) and sets what a project may not (the notices);
  `fleet.rs` checks that closing one agent leaves the other running.
  `tests/screenshots/sidebar.rs` draws the Sidebar boards (full, the floating
  sidebar at 900 px, a search with its words marked, the Archived view, By time), walks
  By time (the switch from the view menu, the bar's View menu and the palette's
  Settings group, the fold of each day group, `⌘1…9`, the way back from
  Archived, the `+` at the search row in the project in front and
  as a stop of the keyboard, the choice read back from `app-state.json` after a
  relaunch), walks Back and Forward (`⌘[`, `⌘]`, the buttons and the mouse's,
  the composer and a sheet, a cycle, closing a session), walks `⌃⇥` and `⌃⇧⇥`
  across two projects (the chooser while `⌃` is held, the list unchanged on
  the way, `⌃` released), walks Archive
  (the menu and `⇧⌘A` on real memory: the row gone at once, the mark on disk, an
  open session closed first, the refusal while a turn runs), Archive all done
  (the ask and its count, `esc` and `⌘W` keep, the button archives, the window
  lands on an empty session whose chips read the newest session that is not archived, a running
  or waiting session stays and refuses, and on fifty-seven sessions it reaches
  every one past the fold and the sidebar's fifty), the Archived view
  (Restore, Delete…, the keys) and search finding an archived
  session, marking it and restoring it on opening, walks a project collapsing (a click on the header, `⏎`, space, `←` and `→`, the
  `+` and `…` and the `⌘`- and `⇧`-click that do not collapse, a drag of a header that collapses
  nothing, the next header as the keyboard's next stop, Needs you
  still listing a waiting row of a collapsed project, `⌘1…9` and `⌘A` counting what is drawn,
  a selection losing the rows a collapse hides, a session that comes to the front opening its project, Rename too, no collapsing by
  time and the way back from it opening the project in front, and `collapsed` kept in `app-state.json` and read at the next launch, not
  written when empty, not undone by the launch's first session, and read leniently), walks selecting (`⌘`-click
  and `⇧`-click over the rows as drawn, a range that replaces the one before it, a session that waits and is two rows,
  a plain click, `esc`, `⌘A` and `⇧↓` `⇧↑` clearing and extending, a row not saved that the keyboard moves past, a session not saved
  that cannot be selected, the selection gone with the view and the search, a
  mirrored row selected with its session, the menu on a selected row and on one
  that is not, Archive N, Close N and Delete N… on real memory with a session
  in use left out and counted, the Archived view's Restore N and Delete N…, and
  the worktrees left as Archive all done leaves them) and walks the float
  (`the_sidebar_floats_in_a_narrow_window`: closed at first, the toggle, `⌘B`,
  `esc`, a press outside it, a choice, docking at 1200 px and floating again at
  900; `the_centre_column_has_the_sidebars_width` checks the column the tray and
  composer measure, and
  `arranging::tests::the_sidebar_docks_while_the_transcript_and_a_pane_fit_beside_it`
  the docking width), the light on a running title (stepped by the headless
  clock in its project: a draw of the shell for each step of the sweep and
  none while the light rests or the sidebar is hidden, none of the session in
  front, none at all while idle), the slot (a state that needs you wins it,
  the git icon in `warn`, `ahead` and `hint` otherwise, `…` in its place under
  the pointer), Needs you (nothing, a session that
  ended in each project, a click that clears the row, the section gone
  when empty, `⌘1…9` never counting it, a waiting row the fold or a collapse hides), that
  a click moves no row and a turn started puts a session on top,
  and, on real memory, a worktree's branch, a drag of a project that moves
  no session, and what `app-state.json` keeps of it (no `order`, no
  `show_all`) and the next launch lists; `directory.rs`, `sessions.rs` and
  `window_state.rs` test the pure parts (the activity order, the fold, the
  mirror and its count, the By time groups with the project named in each row and
  a fold of their own, the keys a file from an earlier build still holds and a
  `group_by` this build does not know). The Sidebar board is the design board (#517); the same file walks
  the rows from the keyboard (`⇥` from the search field, `↓`, `F2`, `⌘.`, `⌘⌫`),
  Rename (the menu's item, `esc`, an unchanged and an emptied field), Delete…
  (asks, `esc` and `⌘W` keep, the button deletes, a running turn refuses, an
  idle open session is closed before it goes and the window lands on the other
  or on an empty one), Close above Delete…, the fold (`▸ N more`, `▾ Show fewer`,
  and that the next launch folds again), the words of rows from dated
  transcripts with no day heading, and
  both toggles, on real memory where a name or a delete must reach
  it. `tests/screenshots/worktrees.rs` walks a session in a worktree: its row,
  strip and the header's menu on scripted sessions (the Sidebar board has one
  such row), and on a real repository `⌥⌘N` (the worktree, its branch and the
  exclude line, the session started in it and listed under the one project,
  the branch read onto the strip and the row, a second beside it with its own
  copy of a file, the title renaming the branch while it may and not once it has
  a commit), the refusal outside a repository, what archiving and deleting ask
  (a clean worktree goes unasked, `Keep the files`, `Remove`, a key that keeps,
  the branch kept every time), a worktree two sessions are in (saved, or open
  and not saved) that is never removed, Archive all done with a clean and a
  dirty worktree and its count, a session closed with nothing saved taking its
  clean worktree and branch and keeping a touched one, and a saved session
  whose worktree is gone; `agent::worktree`'s own tests run on a temporary
  repository (the rule, the git config that hides untracked files, a gone
  folder), the terminal's `--worktree` and `/resume` delete on the real binary
  and the app's slash tests.

### Platforms

The app was designed on macOS and is built, run and gated only there
(`just verify`; CONTRIBUTING, "What is built and tested where"). What the
system must be asked for, and has no portable crate for, is behind one seam,
`platform.rs`: `Platform` (`MacOs`, `Linux`, `Windows`) is plain data and
`Platform::current()` is the only place the build's target is read; each
answer is a pure function of it that returns what to run (`Launch`: a program
and its arguments) and `platform::run` starts the first that can, without
waiting, logging a refusal and never panicking. The unit tests read all three
platforms' answers on any host. `cfg` attributes stay only where the code does
not compile elsewhere: the dock tile and the permission request (Objective-C).
Nothing on Linux or Windows has been run; the rows are written from the tools'
documentation, and the backlog entry "Linux and Windows builds" says what the
machines still have to show.

| | macOS | Linux | Windows |
|---|---|---|---|
| A web address (`http`, `https` only) | `open <url>` | `xdg-open <url>` | `explorer.exe <url>` |
| The logs folder (Settings › Logs; the folder button's tooltip says `Show in Finder`, `Show in file manager`, `Show in Explorer`) | `open <folder>` | `xdg-open <folder>` | `explorer.exe <folder>` |
| A file, with no editor named in Settings | `open -t <file>` | nothing opens (the log says to name an editor) | `notepad.exe <file>` |
| A file, with an editor named | `open -a <editor> <file>` | `<editor> <file>` | `<editor> <file>` |
| The alert sound (`app.sound`) | `afplay Glass.aiff` | `canberra-gtk-play --id message-new-instant`, else `paplay` on the freedesktop theme's file | `powershell.exe` playing the `Asterisk` system sound |
| The notification settings | `open x-apple.systempreferences:…?id=<bundle id>` | none: no page is shared by the desktops | `explorer.exe ms-settings:notifications` |
| The count on the app's icon | the dock tile | none | none |
| A double click on the strip | the system's title bar setting | zooms the window | zooms the window |

- **A file with no editor on Linux opens nothing.** §15 says links open files
  and never programs. macOS's `open -t` and Notepad read a file as text; Linux
  has no opener that does (`xdg-open` starts what the file's type names, a
  `.desktop` file or a script among them), so the person names an editor first
  and Settings' Editor box says so. The editor of Linux and Windows is a
  command (`gedit`, `code`) or a full path on Linux, the full path of an `.exe`
  on Windows (`code` there is `code.cmd`, which is not started by its name),
  started with the file as its one argument. A Windows path loses the
  verbatim prefix (`\\?\`) the file system gave it before an editor or Explorer
  sees it. An editor started directly is waited on for as long as it runs, one
  parked thread for each file; a program that exits with a failure is logged.
- **The sound** tries `canberra-gtk-play` (libcanberra, which plays a sound
  theme's event by id through the desktop's own sound server) and then `paplay`
  (PulseAudio's, and PipeWire's compatible tool). A system with neither logs
  that a program did not start and stays silent. Windows uses PowerShell's
  `SystemSounds` because no sound file path is stable across versions; the
  process sleeps while the sound plays. If a player starts and exits with a
  failure the next is tried.
- **A web address** goes to `explorer.exe`, not `cmd /c start`, on Windows:
  `start` reads an `&` in an address as a second command. Explorer parses its
  own command line too (commas split it; `/root,` and `/select,` start
  programs), so a comma and a quote in an address are percent-encoded there,
  and an address with a space or a control character opens nowhere (§15: links
  open files, never programs).
- **No badge outside macOS.** Windows (a taskbar overlay) and Linux (a
  launcher entry, on some desktops only) need either a new dependency or a
  D-Bus call; the count stays in the sidebar, the notifications and the cards,
  which every platform has. `Platform::has_badge` says so, and the dock tile
  call is the macOS build's alone.
- **Left to the machines** (backlog): what the Settings row named `macOS` says
  off macOS (it reads `Notifications need the Lulu app` today and means the
  bundle), whether gpui's notifications arrive on Linux and Windows with the
  same buttons, the Windows build's console window (no `windows_subsystem`
  attribute), and a set of screenshot references for each.

## 14. Review

The pane's Changes tab is the session's working set: every file a tool of
this session created, edited or deleted, from the io capability's record of
its own writes, never from `git status` (so a change you made in the editor
is not claimed). Each row: a chevron, `M`/`A`/`D`, the path, `+N −M` and a
`…` button; a press on the row opens its diff against the file as the session
first saw it under it, or shuts it, and any number are open at once (the first
file opens by itself). The `…` menu holds what is done to one file: Open in
editor, Revert file… (Remove file… for one the session created) and Copy
path. The toolbar over the list holds what is done to every file: Revert
all… and Commit N files…. A revert asks first, in a box at the top of the
tab that says what else it would discard (a revert is a write of the
session's, gated and recorded; Revert all reverts the files one after the
other, each its own step, and a revert refused stops the rest). Commit N files… (a dialog with a message, which is a plain field, and the
files checked; the commit runs through the shell backend and shows as a `Run`
step). The Steps tab is the TUI's detail view: the step row and where it is
in the walk (`7 of 27 · turn 2`), the step's facts from the trace under it
(its type, status, when it started, how long it took, how long it waited on
you and your answer, its request and the size of its result, §16), the whole
content, search, copy; a node of the Trace view that is no step (a request,
your message, a fold, a wait, the turn) opens a page of its own in a step's
place (§16). Previous and next (the toolbar's buttons and `←→`) go along one
sequence, the trace's walk (`TraceTurn::walk`, the SDK's): every place a
reader can land on, steps and pages alike, across the session's turns, in
the order things happened and are drawn (§16). `←` after `→` comes back to
where it was, and the buttons are inert only at the session's first and
last stop. The tab's count is the number of stops, so a turn saved without a
record counts its message and its answer, and a recorded one its stops as it
ran; where the record did not keep a payload, the page says so in its place
(§13). A step the trace has no node for (your own
`!cmd`) still opens, its turn on the rule, and previous and next go from it
to the stops nearest it. Whatever the pane shows is what the Trace view's
plane has chosen (§16), on either view; a running command shows
its command here and the lines it has printed so far, which its result
replaces when it ends. A click on a thumbnail in the transcript (§15) opens that
image whole in the Steps tab in place of a step, with its format, size and
weight on the rule; `esc` closes the pane, as on a step, and the pane forgets the
image, so `⇧⌘O` opens it again on the steps. `←→`, search and copy have
nothing to do there and are left unbound until a step is chosen again.

A click on a path in the transcript (a step's target, or a code span of an
answer that names a file of the project, §9.8) opens that file in the pane's third tab, **Files** (its count is the files
open), where each open file is a sub-tab in a row under the toolbar: the file's
icon, its name and a close button, its path in the tooltip, the one shown on
`surface` with a `line` border; a sub-tab keeps its width and a row longer than
the pane scrolls. The toolbar is the Steps tab's, for the file shown: the
search field (`Search in this file`, the editor's own search, which marks the
matches in the code and goes from where the reader is; `enter` the next, `N of
M` at its end, `esc` clears it), copy (the file, whole) and the previous and
the next file; `/`, `y` and `←→` do the same while the keyboard is not in the
code or the field. A file already open is read again in its sub-tab; another gets one
after the last; closing the one shown shows the one before it. With none open
the tab says `No file open yet. A path in the conversation opens here.` Under
the row, the path as a breadcrumb (the folders
`muted`, the name `text`, `/` in `hint`) and Open in editor at the right (the
same path as a row's hover button: Settings › Editor, else the system's text
editor); under that the file, read-only, on `surface`, in the highlighter's
syntax colours with line numbers, wrapped. It is gpui-component's code
editor set read-only (no folding, no search panel), so it scrolls, selects
and copies as a code view does and nothing typed reaches the file; a press in
it gives it the keyboard, and its keys are its own (`esc` alone is the
pane's). A span that names a line (`src/bridge.rs:81`) opens with that line a
third of the way down as the current line, the caret at its start. A file
that is gone, binary (a NUL in its first 8 KB, or not UTF-8), over 1 MB or
over 50,000 lines is not shown: one line in `muted` says why (`This file
can't be shown: it is binary`), and Open in editor stays for a file that is
there. `esc` closes the pane; `⇧⌘O` opens it again on Files with the same
file. The open files belong to the session and are not kept between
launches (the tab the pane was on is).

### How the pane is built

Where the pane differs from the first design, and why:

- **An own panel, not a `Dock`.** gpui-component's `DockArea` owns the whole
  window as a tree of tab groups that drag, zoom and persist; the centre would
  have to be a panel holding the transcript and the composer, and the window
  has nothing to drag. The pane is a 480 px column on the right (`sunk`, a
  1 px `line` on its left) that the window lays out beside the transcript at
  every window width (`Workspace::pane_beside`), or in its place when it is
  expanded. Its width is 480 px until its left edge is dragged (320 to 760 px; #458); its width, whether it is open and its tab are kept between launches (#489).
- **Opening.** `⇧⌘O` toggles it on the tab it was on (Steps the first time),
  a click on a step row, a thought or a rejected draft opens that step (and
  chooses it on the Trace view's plane), the turn footer's `N
  files changed` opens Changes, and `/expand` typed in the composer opens the
  last step (your own `!cmd` too) (`ctrl+o` in the terminal). `/expand` is not listed in the palette
  or the menu bar: `⇧⌘O` is the window's name for it. `esc` is the ladder's
  next rung inside it: the commit dialog or the revert question, then the
  search, then the pane; `⌘W` closes the same things. The pane takes the
  keyboard when it opens and when it is pressed, except when a node of the
  Trace view opens it beside the plane: the plane keeps its keys, and its
  own `esc` closes the pane (§16). Where the pane takes the plane's place it
  has the keyboard. Closing the pane gives the keyboard back to the
  composer, or on the Trace view to its plane (unless a question waits, whose
  card keeps it). The row open in the pane is marked `raised` in the transcript.
- **Steps** is `agent::turn::detail`, moved out of the TUI so both read one
  rule: which steps exist (a folded run of reads is each of its reads), what
  a step opens (an edit's whole diff, a command in full then what it
  returned, a read's excerpt, a search's hit lines or a map's rows, a
  thought, a rejected draft), search (case-insensitive, `enter` for the next, `N of M` at the right
  of the field) and copy (`y` copies the content as plain text and says so on
  the lower rule); previous, next and the place on the rule are the
  walk's (above). The content is drawn as lines in `text`, `muted` or `hint`
  by what they are, a diff through the transcript's diff block; a thought is
  shown as the text it is, not rendered as Markdown, so that search can mark
  its matches (in a diff they lie over the code). `↑↓` scroll a row. The TUI's `y` now copies the step's source
  text rather than its wrapped rows.
- **Output streams.** `capability-io`'s `bash` reports the whole lines its
  command prints while it runs (`AgentEvent::ToolProgress`), both streams
  together, within the tool-output budget of 12,000 bytes: a line that would
  pass it is not cut (a cut secret would escape the scrub), the budget is
  said spent (`spent`), and nothing more is held or looked at; the rest shows
  when the command ends. The run loop scrubs every chunk as it scrubs the
  result (the mandatory redaction, a private-key block held until whole, and
  the characters a terminal would obey removed) before it leaves the run. The
  reducer puts the lines on the running step (`Block::ToolCall::progress`), so
  a running `Run` shows its command line, a blank row and the lines so far in
  `text`, `No output yet` in `hint` before the first, `More output when the
  command ends` in `hint` once the budget is spent (so a long build does not
  look frozen), and the tab follows the end while it is scrolled there. The
  result replaces the lines when the command ends with its output. A step that
  settles without it (stopped, denied, timed out) keeps what it printed: its
  content says why, then `What it printed before it ended:` in `hint` and the
  lines. The transcript's row still says `output in the pane`. A `wait` streams the lines of the job it waits on in the same way, from where the model's view of the job's output ends (`tool-metadata.md`, "What a wait and a stop show"), and its content opens on `$ <the job's command>` as a `Run`'s does. A `wait` or a `stop` has a row under its title, `Started by`, that opens the `Run` that started its job (the row of a call a page lists, `pane-call-N`), and a `Run` that started a job has `Waited on by` and its first three `wait` and `stop` steps, then `+N more`; the ties are `agent::turn::job`'s, read once per frame (`Frame::jobs`). The same
  content is in the TUI's detail view, which now lists a running step too and
  follows it by its call id (a parallel call that settles ahead of it does not
  move the view); ACP does not send it.
- **Changes** reads the io capability's record once (`AgentOp::WorkingSet`, when
  the window learns its session and when the tab opens, which also catches an
  editor's change since) and then keeps its list by what the agent tells
  (`AgentOp::WatchChanges`, `AgentEvent::WorkingSetChanged`: one per write or
  revert, the row the file now makes or none), not by asking again after a
  turn, a revert or a commit. The record hears only of its tools' writes, so a
  turn that ran `bash` (`git checkout`, a formatter) is followed by one more
  cold read, and the footer's count and the rows are the disk's again. The tool
  write itself does not wait for the comparison: the file is read and compared a
  moment later, once for a burst of writes. A change heard while a read is out is told again
  over it; a change to the chosen file reads its diff again (`FileSides`) when
  the tab is on show. A session boundary ends the watch (`/clear`, a loaded
  session), so the window follows again once it knows its session. Rows:
  `M`/`A`/`D` in `warn`/`ok`/`err`, the path, `+N −M` (`+N` for
  a file the session created), the first file chosen, `↑↓` to choose. The diff
  is the whole file against its base. A change you make in the editor, or a
  file `bash` writes, is not in it. After a commit the files stay listed: the
  record compares with what the session first saw, not with git.
- **Revert file asks in place.** Pressing it replaces the buttons with the
  question (`Put src/x.rs back to what the session first saw?`, or `Remove` for
  a file the session created) and Revert file / Cancel; `enter` and `esc` do the
  same. Under the question, in `warn`, it says what the revert will discard that
  the session did not write, when there is any: the base is the file as the
  session first saw it, so a revert also drops an editor's change made between
  the session's read and its first write (`This also discards a change made
  outside the session, between its read of the file and its first write.`), or
  after its last write (`… since its last write.`), or both. The io record
  finds the first by comparing what the session read with what was on disk at
  its first write, and the second by comparing what the session last left with
  the disk now (`FileSides::outside`); the pane reads the file's sides again
  when it asks, so the words are as of then. The revert is told to the model
  with its next request, until the model has answered one that carries it
  (`present::reverted`; sessions.md). A revert clears the first of the two
  (it puts the base back), so a later write and revert warn only of what is
  still there. It is `AgentOp::RevertChange`: a write of the session's, gated and
  recorded. Its step, `✓ Revert src/x.rs`, is added to the transcript as the
  revert starts and settles, like your own `!cmd` in the TUI, so it is not saved
  with the conversation. When the gate asks (manual mode) the question carries
  the step's id (`revert-N`, `shell-N`: `AgentOp::RevertChange` and `RunShell`
  take the frontend's call id), so the question card names the step and
  answers it; the card's `esc`, the safe choice, or Stop cancel the run
  (`AgentOp::Cancel` answers it `Denied`: nothing runs), with or without a
  model turn.
- **A revert or a commit asked during a turn is queued.** The question and
  the dialog open as always. Confirmed while a model turn runs (or a question
  of it waits), the op is held by the window (`Queued`): the transcript gets
  no step, the notice says `Revert queued: it runs when the turn ends`, and
  its button reads `Revert queued` (or `Commit queued`), disabled with the
  other, until the turn has ended; then it starts as a step of its own after
  the turn's footer (the step the window adds when one starts would otherwise
  join the turn it is added in and be settled as failed at its end). One at a
  time. It goes ahead of the messages written after it was confirmed (those
  queued before it go first, one turn each), so a follow-up turn never runs on
  a file the person asked to have put back; nothing starts while the pane's
  own run is with the agent. A held commit commits what the person reviewed:
  each file is held as the Changes tab showed it (the record's counts and how
  many times the session wrote it), the record is read again when the turn
  has ended, and a file that changed since drops the commit with `Commit
  dropped: x changed after you asked. Review it and commit again`.
  What happens to a held op when the turn does not end well: **Stop** and a
  turn that ended in a problem still end the turn, so it runs (the person asked
  for it and confirmed it; it is a step of its own, gated as always);
  **`/clear`** drops it (`drop_queued_run`, called where the clear is
  confirmed as well as when the session is cleared, so it never runs against a
  session that is being reset); **quit** says so the first time (`A revert or a
  commit is queued for the end of the turn and quitting drops it: quit again`)
  and drops it the second, with nothing touched on disk; **closing the
  session** (#487) asks as it does for a running turn and names the held op,
  and drops it when the person closes anyway.
- **Commit N files…** is a dialog over a scrim (the one the design allows): a
  message field, every changed file checked, Cancel and Commit (`⌘⏎`). The
  message is a plain field: a draft from the aside agent would be a model call
  with the diff in it each time the dialog opens, and is left for later. It
  runs `git -C <project> --literal-pathspecs add -A -- <files> && git -C
  <project> --literal-pathspecs commit -m <message> -- <files>` through
  `AgentOp::RunShell` (`-C`, because the shell keeps the directory a model's own
  `cd` left it in; literal, because a file named `[id].tsx` is that file and not
  a pattern that takes `i.tsx` with it), which the permission gate sees as a `bash` call (a rule
  kept for it covers the model's `bash` too), and the transcript shows a `Run`
  step with the command in full in the pane. Only the files checked are
  committed, whatever else is staged.
- Tests: `tests/changes.rs` gives the window a stand-in agent that counts the
  ops it is sent: the list is read once, the changes the agent tells move the
  rows with no further `WorkingSet`, and a change heard while the read is out
  is not lost. `tests/screenshots/boards.rs` draws the Working board's pane
  (`app-working-pane-dark.png`) and the Done board's (`app-done-pane-dark.png`,
  `-light.png`, and the commit dialog), and `review.rs` runs the real agent: a
  fake model writes three files, a revert removes the one the session
  created, a commit takes the one file checked, a revert asked during a slow
  turn is queued and lands after its footer as a step of its own, and a
  command that prints a line, waits and prints another has its first line in
  the pane while it still runs.

### The Terminal tab

The pane's fourth tab is a terminal: the person's own shell, in a window of
the pane's body, for the things you would otherwise leave the app to type. It
is a simple one by intent: it runs a shell, draws it in the theme, takes keys,
a paste and the wheel, and nothing else of what a terminal application does
(Left for later, below).

- **Opening.** Pressing the tab, or `⌃`` (the View menu's Terminal, Help's
  Composer group): the pane opens on the tab and the keyboard goes to the
  shell. `⌃`` with the keyboard already in the shell closes the pane, as the
  editors' terminal toggle does; from anywhere else it brings the shell back.
  The tab has no count and no toolbar. `⌃`` was free: nothing in the keymap,
  the library or the system's own bindings the app takes uses it. It is bound
  in the window's context like the other chords of the pane, so it works with
  the composer, the pane or the shell holding the keyboard.
- **One shell for each session, started when the tab first draws.** The shell
  starts in the session's folder (the project's folder, or the worktree of a
  session made in one), sized to the box the tab gives it, so that it never
  starts at a size it is then resized from. It keeps running while the pane is
  closed or on another tab and is hung up when the session closes, which asks
  first while the shell runs (§13; the window's own closing goes the same
  way: the PTY is told to shut down, and the child is sent a hang-up). The tab is one of the tabs the window keeps
  between launches: a launch that finds the pane open on the Terminal tab
  starts a new shell in the first session's folder when it draws, a fresh one;
  what was on the screen of the last is not kept.
- **It is the person's terminal only.** Nothing in it reaches the agent: it is
  not a tool, it is not in the conversation, the permission gate does not see
  it, and no code of `sdk/` or `capabilities/` reads what it shows or types
  into it; nothing of it goes through them. **Its shell is not sandboxed**,
  like the `!cmd` of the composer ([sandbox.md](sandbox.md): the sandbox is
  for the model's commands, and what you type is yours): it has your
  environment and your files as a terminal window of your own would, and
  `TERM` is `xterm-256color` and `COLORTERM` `truecolor` in it. That is
  the same as with any terminal of yours, not more: a command the model runs
  can in principle open the shell's pty device and read or type into it, as it
  could any terminal of the person's, because the sandbox lets commands read
  everywhere and write under `/dev` (macOS) and `/dev/pts` (Linux), and
  Windows has no sandbox. So the line is that the app gives the model no
  way to it, not that the model's commands cannot reach it. (Left for later: deny
  the pty devices, `/dev/pts*` and `/dev/ttys*`, in the sandbox.)
- **Built on `alacritty_terminal`** (Apache-2.0; the emulator, the PTY and the
  event loop, with no other PTY crate): `tty::new` is a Unix pty and, on
  Windows, ConPTY, `EventLoop` moves the bytes on a thread of its own, and the
  grid is the emulator's `Term`. The shell is the one Alacritty starts when it
  is given none: `$SHELL`, else the account's login shell, on macOS through
  `login` as a login shell, and on Windows `powershell`, which is what
  Alacritty starts there when it is given none (not `%COMSPEC%`). What the thread has to tell the
  window crosses in `bridge::channel` and never in a `futures` one (the
  clippy list says why): a burst of output is read as one batch and the tab
  drawn once. A program that asks the terminal something is answered: its
  cursor position and device reports, the colours it asks for (OSC 10, 11, 4,
  in the palette in force), the window's size in cells and pixels, and a copy
  to the clipboard (OSC 52, copy only, which is Alacritty's default). That is
  an exposure to name: a program in the shell, or text it prints (a `cat` of a
  hostile file), can replace the clipboard without a key from the person, as in
  any terminal that has OSC 52 on. It is kept as it is for now, and the
  clipboard is never read by the program.
- **Theme.** The colours are `theme::terminal::Ansi`, a function of the
  tokens in force (`Ansi::of(&Tokens)`), so they follow the preset, the mode
  and the person's adjustments; the grid reads them as it paints and a change
  of the look is the next frame, with nothing kept. The ground is `sunk`, the
  pane's own; the text is `text`; the cursor is `accent`, with the ground or
  `text` on it, whichever reads. The six hues are the status roles the theme
  already steps to read: red `err`, green `ok`, yellow `warn`, blue
  `mode_auto`, cyan `chip_paste` and magenta `ahead` turned to 300°, each
  stepped (`derive::legible_on`) to 4.5:1 on the ground; the bright ones are
  the same hue with more contrast against the ground (lighter on dark,
  darker on light). Black and white are greys that read as text on the ground,
  at 3:1 (`GREYS`; 4.5:1 would make a black on dark or a white on light a mid
  grey, no longer the dark or light end of the sixteen). On dark, black is the
  text faded toward the ground as far as 3:1 allows, white is `muted` and
  bright white `text`; on light, black is `text`, white the text faded to 4:1
  and bright white to 3:1 (the lightest that reads); bright black is halfway
  from black to white in both, so the four go from dark to light in order. The
  swatches (a cell's ground) therefore always stand 3:1 or more off the ground
  of the grid. The 256-colour table is the sixteen, the
  6×6×6 cube and the 24 greys, and a truecolor cell is drawn as it says.
  Faint (`SGR 2`) is a part of the way to the ground. A test goes over every
  preset in both modes: sixteen colours that differ, the text reading on the
  ground at 4.5:1 or more, the cursor seen, each hue at 4.5:1 and its bright
  one above it, and black, bright black, white and bright white each at 3:1 or
  more, in that order from dark to light and far apart.
- **Type.** The theme's mono face (Geist Mono) at the code size of the `Ui`
  slot at the text size in force (`theme::terminal::Metrics`: 12 to 16 px),
  on a row 1.4 times as tall, rounded to whole pixels. A bold cell is the
  `STRONG` weight the embedded faces have; italic, underline (any of the
  styles) and strikethrough are drawn. The cell's width is the face's advance,
  and each row is shaped as one line with the grid's width forced on it
  (`force_width`), so a character is a column wherever it stands, a wide one
  takes two and the mark that combines with a letter stays on it.
- **Drawing** is one element in the tab's body (`terminal/mod.rs`): it
  measures a cell, fits the grid to its box (`Size::fit`: whole cells, never
  under 2 columns by 1 row), tells the emulator and the PTY when the grid
  changed, reads the emulator's grid under its lock into a frame (`frame.rs`:
  rows of text, the styles that run along them, the fills behind them, the
  cursor, every colour resolved through the palette) and paints it: the
  fills as one quad for each run of cells with a ground of its own, the text a
  row at a time, then the cursor. The cursor is a thin beam (1.5 px on a
  Mac, 2 px elsewhere) that blinks at the composer's caret's beat (500 ms on, 500 ms off) while the shell has the keyboard,
  and stays on for a beat after a key; a program can ask for another
  (DECSCUSR: an editor's block, an underline, a steady cursor), which is drawn
  as asked. A block cursor in a shell that has the keyboard is the cell drawn
  in the cursor's colours; without the keyboard any cursor is the outline of
  the cell, steady; a hidden cursor is not drawn. Inverse swaps a cell's
  colours; hidden draws nothing. The wheel scrolls back through the history
  (10,000 lines) and any key, a paste included, returns to the bottom; on the
  alternate screen of `less` or an editor, where the program has asked for it
  (`ALTERNATE_SCROLL`), the wheel is the up and down arrows.
- **Keys** (`terminal/keys.rs`, xterm's), in two ways. **What a key types is
  the platform's text input's**: the grid registers an input handler as it
  paints (`ElementInputHandler`, with `Terminal` as its `EntityInputHandler`)
  while it has the keyboard, and the text that arrives there is written to the
  shell as it is, with its line ends as `CR`. So a character made with
  `AltGr` (Windows reports it as `Ctrl+Alt`: `@ \ | { [ ~` on a German or French
  layout), with `Option` on a Mac, with a dead key, or committed by an input
  method is typed as the layout and the input method made it, and is written
  once: `key_down` leaves such a key alone (it does not stop it) and only
  the named keys and the chords below are encoded. **The rest is `keys.rs`**:
  Return `CR`, Backspace `DEL`, Tab, `⇧⇥` as `CSI Z`, `esc`; the arrows, Home and
  End as `CSI` or, when the program asked for application cursor keys, `SS3`,
  and with a modifier as `CSI 1;m`; Insert, Delete, `⇞` and `⇟`; `F1` to `F12`
  with their modifiers; `⌃` and a letter (and `@ [ \ ] ^ _ ?`, and space) as
  its control character, but not when `Ctrl+Alt` made a character of its own
  (`AltGr`: that is text); `Alt` as Meta, `ESC` before the key (the character
  it types, so `Alt+.` and `Alt+Shift+1` work). On a Mac `Option` composes
  characters, so it is Meta only where it made nothing of the key (the key's
  character is the one typed); on a US layout `⌥B` is `∫`, which is typed, so
  that a Mac with a German or Nordic layout can type `@ [ ] { } | \ ~`. Word
  movement on a Mac is `⌥←` and `⌥→` (`CSI 1;3 D` and `C`), which a shell can
  bind, and the Meta of `⌥B` or `⌥F` waits for a setting that turns the
  composing off (left for later). A key with `⌘` held is never the shell's: it is the app's (`⌘K`,
  `⌘W`, `⌘B`, `⌘1…9`, the text size and the rest still work with the shell
  holding the keyboard), and so are the chords of the keymap that use `⌃`
  (`⌃⇥`, `⌃⇧⇥`, `⌃``). In the shell's key context the window's `⇥`, `⇧⇥` (Cycle
  mode) and the library's `⌃C` (copy a selection) are taken away
  (`keymap::TERMINAL`), so that Tab completes, `⇧⇥` is back-tab and `⌃C` is
  the interrupt. `esc` is the shell's too, so it does not close the pane while the keyboard
  is in the shell: `⌃`` and `⌘W` do. Paste is `⌘V` on a Mac and `⌃⇧V` or
  `⇧Insert` elsewhere (`⌃V` is the shell's), written as bracketed paste when
  the program asked (`ESC [ 200 ~`, with any escape in the text taken out so
  that it cannot end the paste) and otherwise with its line ends as `CR`. `⌃⇧C` off a Mac is
  swallowed rather than sent as an interrupt: it is the copy key there, and
  there is nothing to copy yet.
- **When the shell ends** (the user typed `exit`, or it was killed) the grid
  stays as it was, and a line under it says `[process exited]` (with the code,
  when it is not 0), and a Restart button, which `enter` is too while the
  keyboard is in the tab: a new shell starts in the session's folder. A shell
  that cannot be started (no PTY, no shell) says `Could not start the shell:`
  and why, in the same line, with the same button.
- **Platforms.** One code path, with no `cfg` of its own: Alacritty's PTY is
  a Unix pty and ConPTY, and the only platform answer in the tab is which key
  pastes. The tab's code is checked on Linux (a shell was started, typed into
  and read back through the real window in a throwaway test), and its use of
  Alacritty's API compiles for `x86_64-pc-windows-msvc` and for both macOS
  targets, built alone; the app as a whole is not built for Windows or macOS
  from Linux (CONTRIBUTING, "What is built and tested where"), so what has not
  been seen is the tab running on Windows (ConPTY's behaviour, `powershell`).
  Its look is the board `app-terminal` (§11, macOS like every board): a live
  shell is not a reference, so the board's grid is the emulator fed a fixed
  byte fixture (`Workspace::feed_terminal`, which a scripted window calls and
  the app never does: a terminal with bytes fed starts no pty and no process
  as it first draws, at the size its grid fits, where a shell would start).
- **Tests.** `theme/terminal.rs`: every preset in both modes; the 256-colour
  table; the metrics. `terminal/keys.rs`: the bytes of each kind of key and of
  a paste, and that a character made with `AltGr` or `Option` is no bytes of
  the key's (it is text). `terminal/frame.rs`: a `Term` fed a fixed byte fixture and read
  back through the palette (the sixteen colours, 256 and truecolor, inverse,
  styles, a wide character, the cursor in each state, a program's own palette)
  and the cols and rows a box fits. `terminal/session.rs`: a session fed
  bytes holds them, and has no shell to end. The board `app-terminal` draws a
  fixture of the same kind (§11). No live shell is in the gates.
- **Left for later.** Selection and copy (with `⌘C`, `⌃⇧C` and the mouse); the
  mouse reported to the program (modes 1000 to 1006, so that an editor in the
  terminal takes clicks and the wheel); the composition of an input method or
  a dead key drawn at the cursor (the text is held and not drawn: the commit
  is typed, and the candidate window is put at the cursor); `Option` as Meta on
  a Mac where it composes, as a setting; the sandbox denying the pty devices
  to the model's commands; search in the scrollback; links; more than one
  terminal for a session, and a terminal beside a conversation that is not the
  pane's tab (a bottom panel); the title the program sets; the bell; focus
  reports (`CSI I`, `CSI O`); the kitty keyboard protocol; the shell's title
  and exit in the sidebar.

## 15. The transcript

How the transcript differs from the first design, and what it adds:

- **Rows, not turns.** The list (`MessageScroller`, gpui-component's virtual
  list that follows its tail and offers a jump button) holds one row per
  block of a turn (your message, each thought, answer text and step, the
  footer), one for a work that is folded and one per step of an opened fold
  of reads, so a session of two thousand steps costs the rows in view.
  `plan.rs` says which rows exist and how much space sits above each (28 px
  between turns, 12 px inside a turn, 6 px between one step and the next,
  and between the work row and the work's first row when that is a step or a
  thought (a thought is drawn as a step); 12 px when the work opens on a line
  of narration or a rejected draft, as anywhere else in a turn); after an event only the rows that
  changed are measured again. The reducer's turns are read once per batch of
  events into a frame that shares every block the batch left alone
  (`frame.rs`), because `Transcript::turns` costs the whole conversation per
  call; a turn that is done is read again only if the reducer gave it another
  block (a command's output lands in the turn before it), and a new
  conversation resets the list. The frame also holds where each turn's work
  ends in its blocks (`FrameTurn::work`, `agent::turn::work_end`), bounded by
  where the turn itself ended (`TurnView::body`): a `!cmd` printed after the
  turn, kept with it, is neither work nor one of the steps its work row counts.
- **The turn rail.** A conversation of two turns or more has the turn rail
  (§7) at the list's right edge, left of its scrollbar: the turn whose rows
  hold the middle of the list's view is current, and a press on a dot
  scrolls to that turn's first row, its message (nothing opens). The list
  stops following the end, and `Latest` shows, when that
  row is above the last screenful; a turn in the last screenful leaves the
  list at its end, still following what streams in. Which turn is in
  the middle is read from the rows in view and the heights the list already
  measured (`ScrollerState::in_view`); the turns are summed up by the SDK
  (`Transcript::turn_summary`), each turn that ended once, and nothing is
  read for a conversation of one turn, so the 2,000-step session pays
  nothing for it.
- **The gutter.** The rows end at the turn rail's gutter, not at the
  composer's right edge, in a column narrower than about 890 px (the measure,
  760 px, and a gutter at each side: beside an open pane, in a small window,
  or at 1100 px with the sidebar open): the part of the rail that hears the
  pointer at rest
  (20 px from the column's edge, clear of the scrollbar, then 8 px of
  room, then 4 px before the rail's 26 px reach) and the 8 px a
  row's hover tint reaches past its words, 66 px at the default
  text size and more with the text, derived from the rail's own sizes
  (`rail::Metrics::gutter`) so the two cannot drift and the rail at rest
  takes no row's pointer. In a wider column the centred measure ends further
  in than that and the gutter is empty room ("The column", below). It is
  there in every session, with one turn or
  fifty, rail or none, so nothing re-flows when a second turn begins; a
  right-aligned meta, a fold row or a card in the list ends before it, and a
  bubble is held to the column inside it. The live area and the composer
  keep the column's margin and measure. The rail
  under the pointer (its wider, unpainted hit area) may reach a few
  pixels past the gutter over the rows.
- **Images.** A message's image parts are not in the reducer's blocks (it holds
  the words), so the conversation keeps them beside it, one list of pictures per
  turn (`Conversation::pictures`, filled when a turn begins with images and
  when a saved session is replayed: a user message's image parts are what the
  agent recorded with it, through the memory capability's store, as the TUI
  reads them). Each is a thumbnail in a row under the words, in a 144 × 96 px
  box of its own whatever the image or its state, so a decode that ends never
  changes the row's height. A `Picture` is the part's media type and base64 with
  a hash of both, **taken off the window's thread** (it reads up to 6.7 MB of
  base64) the first time the picture is drawn; what is drawn is a copy decoded
  and cut down to 320 px (the pane's: 1600 px) off the window's thread, kept in
  `pictures::Cache` by that hash and size, so an image sent twice or drawn on
  every frame is decoded once. One cache serves every session of the app (a
  GPUI global, so an image seen in two sessions is decoded once), holds 96 MB
  of bitmaps and lets go of the oldest; each image it lets go of, or holds when
  the app ends, is released from the GPU as well (`App::drop_image`: GPUI keeps
  a painted image's texture until it is told to drop it). Only a row that is
  drawn asks for its copy. The limits of what may be attached are the SDK's
  image loader's, applied when the image is dropped (§9.1); an image part that
  is here has passed them, so nothing here checks a size or a format again, and
  one that cannot be decoded says `can't show this image`. A click opens it in
  the pane (§14). After `/resume` the thumbnails come from the saved image
  parts; history keeps image parts as they were, and a turn that compaction
  replaced by its summary is one turn of words, so it has no thumbnail.
- **Folding.** What folds is a turn's work, never the turn. A done turn
  splits where its answer begins (`agent::turn::TurnView::work`):
  your message first, then the work, everything between your message and the
  answer: the thoughts, steps and narration up to the last step, and the
  thoughts, blank text and rejected drafts that directly follow it, so a thought
  after the last step is in the fold, never a row of its own between the
  work row and the answer; then the answer, the problem if it ended in one,
  and the footer (a `!cmd`
  printed into the turn after it ended stays after the footer: it is not
  work). When the work is three rows or more (the rule is every frontend's,
  `agent::turn::folds_work` and `WORK_FOLDS_AT`; the app counts its rows, a
  fold of reads one row, a thought one, a narration one) it is drawn as one row,
  `▸ 52 steps · +167 −5 · 5m 59s` (`turn::work_row`: the facts as
  `agent::present::WorkFacts` says them, `+A` in `ok` and `−D` in `err`, the rest in
  `muted`, `raised` under the pointer; nothing for a saved turn, which has no
  steps), between your message and the answer. A click opens the work in
  place: the row turns `▾` and the work's own rows, the ones the turn
  showed while it ran, stand under it behind a 1 px `line` rule 6 px from the column's edge
  (`Row::inside`; the rule runs through the space above each row so it is one
  line), the answer under them; another click shuts it. It is
  `Opened.turns`, "work open", so a search hit in the turn opens the work
  (`reveal_turn`). Work of fewer rows is left as it is, and a turn with no
  step has no work row: message, answer, footer. The last turn folds as the
  others do, once it is done (`TurnView::done`, the turn's idle, not the
  footer): its steps are in view while it runs, even while a question waits on
  you, and are one work row the moment its answer is complete. Its answer, its
  footer and what you were reading stay: the rows of the work leave the list in
  one splice, so a reader at the end stays at the end; one reading the answer
  keeps their place in it, even when its last words, the footer and the fold
  come in one frame (`plan::change` keeps a row whose place is in both lists
  and measures it again); and one who scrolled up into the work has the work
  row at the top of the view (the list moves the view to it when the rows
  under the reader go, as when a click shuts it), never taken to the end. A turn that ended in a problem (`FrameTurn::problem`: a stop,
  an early end, a failure, the agent gone) stays open while it is the last turn
  (`plan::foldable_work`), and folds its work like any other once the next turn
  begins, keeping its message and its problem block, which stands where the
  answer would be; an earlier such turn is folded, as before. What you open by a
  click on a work row is `Opened.turns` and is kept, the last turn's too, even
  after the next turn begins; a search hit (`reveal_turn`) opens the work only of
  a turn that folds now, so a running turn, or the last that ended in a problem,
  is not remembered as opened. A resumed session shows its last turn folded on load, as a turn that just finished (its turns read back from the record are done). Your message and the answer never fold. A saved
  turn with no record of its steps has neither a work row nor steps; the
  notice above each run of them (§13) is unchanged. There is no first-sentence
  summary in the list: it was the folded turn's, and a first sentence is not
  a summary (`TurnView::summary` stays, as the body of the notification a
  finished turn posts).
- **Copy, part by part.** Every part of a turn you can see copies on its own,
  from a 20 px copy icon at its end that shows while the pointer is over the
  part (`button::Copier`, a GPUI group per part): your message (your words
  alone, left of the bubble at its foot: the room there is always free, and
  the control shows while the pointer is over the bubble or the control), each answer block (the
  Markdown as the model wrote it, not the app's links, at its bottom right), a
  fenced block of it (the code alone, in its top-right corner, the Markdown
  library's place for it, beside the language it names there; it shows while
  the pointer is over the answer), a step (its target, the path or the
  command, after it, with open in editor for a path) and a thought (its text,
  after `▸`). A folded work has none: open it first. The copy is scrubbed of
  what a terminal would obey, as `/copy`'s is. Once pressed it is `ok`'s
  check, labelled `Copied`, for 1.5 s (a timer, not the window's tick), one
  part at a time; its click goes no further, so copying a message does not
  show it whole. The icon's room is kept while it is hidden, so hovering never
  moves a row, and it fits a 20 px line. Showing only under the pointer is
  the one place a control is hover-only: the keyboard's way to the same text
  is `/copy N` for an answer (§10), `↑` in the composer for your messages,
  and the pane's `y` for a step's content. Three or more settled reads or
  searches in a row are one row, at the places `agent::turn::steps::fold_spans`
  gives (the one rule `fold_runs` also follows); the fold row is `✓ Read 3
  files ▸ 31ms` and a click opens the members one level in.
- **Steps.** The meta is `present`'s: `+1 −1 · 12ms` for an edit (`+12` for a
  new file, which has nothing removed), `112 lines · 12ms`, `running 14s ·
  output in the pane` for a `Run` and a `Wait`, in whole seconds as the TUI's live line
  counts them (`present::whole_seconds`). A `write` over a file that was
  there says `Edit`, as the TUI's row does. A settled `Run` shows its time
  only, not the first design's `41 lines · 18.2s`: no size is defined for a run that
  worked. A failure's reasons sit under the row behind a 2 px `line` rule.
  Hover shows open in editor on a row whose target is a path, and a copy of
  the target (a path or a command) on every row; the path itself is a link. A click on a step opens it in the pane (§14); an
  edit's chevron at the end of its row shows its diff under it, as the Light
  board does.
- **Links open files in the pane, never programs.** A click on a path opens
  the file in the pane's viewer (§14); its head's Open in editor, and a row's
  hover button, hand it to the editor. A path comes from the model (a step's
  target, a code span in its answer), so a link opens only a regular file
  inside the workspace, resolved without following links
  (`capabilities_core::workspace_fs`); the editor gets it as text: `open -t`, the default text
  editor (Notepad on Windows; Linux has none, §13 "Platforms"), until Settings ›
  Editor names one. A folder, an application bundle, a
  path outside the workspace or a link does not open. An answer's `lulu-file:`
  link is followed only if the app itself made it from a code span that names
  such a file; one the model wrote is not.
- **Diffs** (§9.7) are drawn under their edit when the person asks for
  them (chevron or click), closed by default: the Done board shows them
  closed (under the folded work of its last turn), the Light board open, and
  the app does both. What the rows are is
  `agent::turn::diff`'s plan, the TUI's own, drawn in both: one row of
  context, a hunk headed by the definition it sits in (`⋯ fn keys · lines
  2–4`) unless it starts the file, a fold after twelve rows that says `… 21
  more lines` (code rows, never a header), a new file's first three rows;
  clicking the fold shows the whole diff with the three rows of context of a
  unified diff, as the TUI's detail view does. Syntax colours are
  gpui-component's tree-sitter highlighter over the file as the call saw it
  and as it left it, for the grammars `Cargo.toml` enables (Rust, Bash,
  Python, JavaScript, TypeScript, TSX, Go, C, C++, Java, CSS, HTML, TOML,
  diff; JSON always); any other file is drawn in `text`. A diff is drawn
  again in the theme in force. Enabling the grammars holds `capability-io`'s
  ast-grep at 0.45.2, which shares tree-sitter 0.26 with gpui-component (the
  `links` key allows one tree-sitter in the lockfile; ast-grep 0.45.3 and later
  ask for tree-sitter 0.27, which gpui-component 0.7.3 does not accept).
- **Answer** (§9.8). A code span that names an existing file of the
  project (`path` or `path:line`) is a link; fenced code is on `surface`
  with the syntax colours. The links are made once, when an answer's text
  changes, never while drawing.
- **The column** (#515, then the capped column). The transcript's rows, the
  live area and the composer share one measure, held to 760 px
  (`views::MEASURE`, `empty::WIDTH`: the welcome's block, so the composer
  keeps its width when the first message goes) and centred in the centre
  column. #515 took the 880 px cap off the transcript because the text and the
  box it answers sat on two measures; capping the composer with it passes the
  same test, text and box share one width at 1100 and at 1800 px, and the
  measure is the shorter one: a line of prose is about 115 characters, not 265
  at 1,800 px. The column's left edge is `views::column_side`, the margin
  (`COLUMN_MARGIN`, 16 px) or what centres 760 px, whichever is more, and the
  rows, the live area (`views::centred`) and the composer all start there, so
  they start on one line at every width. Below 760 px and the margins nothing
  is capped and the layout is the old one: the 16 px margin at the left, the
  rail's gutter at the right. The turn rail stays at the list's right edge,
  by the scrollbar, not at the column's: in a column under about 1,400 px its
  caption reaches into the column, over the bubbles, while the pointer is on
  the rail. What the cap costs: the empty sides (234 px each at a 1,228 px
  column, 520 at 1,800); a `Run` row shows about 75 characters of its command
  where it showed 135, cut with `…` as before, hover copies the whole and a
  click opens the step in the pane; fenced code past about 95 columns scrolls
  sideways, a diff shows about 90 columns and cuts a longer row at the block's
  edge, as it does in a narrow window (its whole is one click away in the
  pane, which expands to the window); a table wraps its cells and one too wide
  scrolls; answers are about one and a half times as tall at 1,228 px.
  Nothing breaks out of the column. If the cut hurts, the escape the design
  names is the app's own blocks (a diff) keeping their left edge and growing
  right to the rail's gutter; fenced code and tables are drawn inside the
  Markdown library and cannot follow.
- **The bubble.** Your message is a bubble at the column's right edge
  (`turn::user_bubble`): as wide as its words and no wider than 78% of the
  column's content (`Paint::measure`, the width the rows have between the
  column's side and the gutter), on `surface`, 12 px round, 14 px across and
  8 px down inside, no accent bar: the side and the ground say whose words
  they are, and the right edge is an index of the turns. The `@path`s in it
  are `tag_path` and a `/command` `accent`, as before; lulu shows no time on a
  message. The copy control ("Copy, part by part") is left of it, 6 px away,
  bottom-aligned. A message of more than six lines shows its first five and
  `… N more lines` in `hint` inside the bubble (the terminal's rule, tui.md
  §9.4; lines are the message's own, a line that wraps counts as one, so a
  message of one long paragraph shows whole); a click on it shows the whole
  message and the control then says `Show less` (`Opened.messages`).
  Thumbnails sit inside, under the words (`images::row`). A pasted block is
  drawn in the same face as the rest of the message: the mono rows the design
  sketched for a paste are not done, since the message holds its words and not
  what was a paste.
- **The Markdown scale** (#515). The app owns it, in `theme::text_view_style`
  (and `theme_config` for what is a colour of the theme), and no view names a
  size: body Inter 14 px on a 22 px line (`Slot::Body`), blocks 10 px
  apart, h1 18 px, h2 16 px, h3 to h6 14 px (the library draws every heading
  semibold in `text` and puts about a line above and a little under it),
  inline code on `raised` in `text` (the library draws it in the theme's mono
  at 0.875 of the body, 12.25 px where the design says 13), fenced code on
  `surface` in a 1 px `line` border with an 8 px radius (the diff block's), a
  table in a `line` border with its header row in `hint`, links in `accent` (the
  theme's `link`; they were `tag_path` blue; a file path is a link, so the same
  chip in `accent`, underlined by the library at 0.4 opacity, which no style
  turns off), a block quote's 2 px `line` bar and its `muted` text and the
  rule's 1 px `line` as the library draws them. What the library cannot style is
  in [the backlog](../backlog.md) (inline code's size, the link underline, a
  list marker's colour, a list's indent and item gap, a heading's gaps and the
  muted h6).
- **Footer.** `24.8s · 6.1k in · 412 out` on every turn that ended, and on the
  last turn
  ` · N files changed` from the io capability's record (`AgentOp::WorkingSet`,
  asked when a turn ends). It is the session's count, so earlier turns do not
  carry it. It links to the Changes tab (§14).
- **Reasoning** (§9.5). `◇ Thought for 3s ▸`; a click reads all of it in the
  pane's Steps tab (§14); live, `◇ Thinking…` and the
  last three rows.
- **Live area.** Under the list while a turn runs: the critter (§4, 44 px, in the
  scene of the phase, §5), the word for what
  the turn does (`agent::turn::Phase`) with the light crossing it, the time in
  whole seconds and the tokens. It has no Stop of its own: the composer's send
  button is a square Stop while a turn runs (§9.1), and `esc` stops too. The light starts at the first
  letter each time the word changes and stops while a question waits. Messages
  queued behind the turn are rows under it with edit (the text goes back to
  the composer, ahead of what is typed) and remove. `Workspace::queue_message`
  holds one, and the composer sends the queue when the turn ends.
- **Nothing animates on a frame callback, but the running line, the critter and
  the neurons.** The ring, the light and the clocks move with one 80 ms tick of
  the window (as the TUI's), which runs only while a turn does: a library
  animation asks for a frame at the display's rate and draws the whole window
  each time. Three things ask for frames continuously, each a cached view of its
  own that draws nothing of the session: the running line's band (§5, §7)
  and the critter on the live line (§5, `views::live_mark`) while a turn runs,
  and the neurons under an empty session (§9.16), on their own 33 ms timer.
- **gpui-kit 0.7.3** (#495). gpui-kit, gpui-pre and gpui-component-macros are
  pinned exactly (`=0.7.3`, `=0.3.9`, `=0.7.3`). Moving from 0.6.1 changed what
  some of the references draw (Help and Settings are unchanged);
  they were re-blessed after every diff was read:
  - an answer's Markdown is drawn at the 14 px §4 gives it (0.6.1 drew it at
    13 px), with a taller line and a deeper list indent;
  - the composer's text, typed or placeholder, moved 8 px to the left, onto the
    left edge of the tray's other text (the `Editor`'s inset changed);
  - on the Context boards (both themes, and the limits board) the `Compact now`
    button's label moved about 1 px, and on the Sidebar and Sidebar narrow
    boards, which show notification cards, the `Open session` label of the second card did, by the same amount;
  - on the States board the transcript's scrollbar thumb is longer (the
    list is a little shorter).
- **Inline code in a wrapped paragraph** (#495). #451 saw `TextView` in 0.6.1
  draw the word before an inline code span on a line of its own;
  [longbridge/gpui-kit#3046](https://github.com/longbridge/gpui-kit/pull/3046)
  ("prevent inline-code fragments from wrapping twice", in 0.6.2) is the
  upstream fix that matches it, and the app's Markdown styling has no
  workaround. The headless renderer did **not** reproduce the symptom on 0.6.1
  (the new paragraph on the Done board at 1100 px, and the turn still at 1280
  px, both drew correctly there), so the Done board's paragraph with two spans
  that wraps is a reference for how it looks on 0.7.3, not a proof that it
  fails on 0.6.1; the symptom was seen in the real window only. It stays on
  the list of what a person has to check in `just run-app`
  ([backlog](../backlog.md)).
- **ast-grep.** `capability-io` moved from 0.44 to the exact `=0.45.2`, the
  last release asking for tree-sitter ^0.26.3 (0.45.3 and later ask for
  ^0.27.0). `deny.toml` lost the `bzip2-1.0.6` allowance, whose crate
  (`libbz2-rs-sys`) is no longer in the graph, and its GPUI-tree ignores were
  re-checked against 0.7.3 (all three crates are still in the tree).
- **Scripted sessions.** A window on a held clock does not tick, and
  `Workspace::advance_clock` lets a script give its steps the times a board
  reads, so the screenshots are the same on every run. The tests assert on
  the rows by id, on their `aria` label, value and expanded state, and on what
  a click does.
- **The palette's and the Files dialog's filter.** Both are 15 px
  (`Slot::Filter`). `Command` fixes the size of the field it draws, so
  the palette turns its own field off (`searchable(false)`) and draws an
  `Input` of its own in the header, which feeds the same query to the same
  rows and clears on `esc` before it closes. The Files dialog moved the
  project to the footer and the current folder into the filter as a muted
  prefix; the picker's state, the multiple selection and what `enter` writes
  are as before. `FileEntry` gained `len`, the size the walk already read,
  for a file's row.
- **Only open-ended overlays have a filter (#530).** Since #523 every popover
  drew a filter row; now `popover::Sheet` has a `filterable` the builder sets
  (Model; Skills was one until it moved to Settings), and `views::popover`
  draws the row only for those. On
  the others a letter jumps to the next choosable row whose label starts with
  it (`Sheet::type_char`), and `space` does nothing. Help's
  Popovers rows gained `letters`; a popover's own keys row leaves it out. The
  choice is an argument of `Sheet::new` (`popover::Filter`). The Mode,
  Profile, Effort, Clear and Status sheets lost their filter row; the new
  `app-effort-popover` board pins one without it (and its 8 px of list
  padding), `app-model-popover` keeps its own (the headless `commands` flow
  asserts the Status sheet has no filter row, that letters jump on it, and that
  Skills has one).
- **The provider and model switchers.** The tray's model fact, which opened
  the one centred popover left (every provider a group, a filter row, a
  detail line and a keys row), is now two facts with a rule between them,
  the provider and the model, each opening a menu over itself (§9.12): the
  provider menu lists the providers, the model menu one provider's models
  under a search field, and the row in use is ticked in `accent`.
  A provider that does not work is marked in `err` with the alert icon,
  from SDK state the TUI and ACP can read too
  (`agent::model_ops::provider_problem`, `ModelListState::problem`). The
  reasoning fact lost its sentence for one or two words behind a brain
  (`agent::reasoning_brief_shown`, `present::effort_title`: `xhigh` is
  `Extra`), and its menu names its levels by their titles and leaves out a
  locked row while another can be chosen. The dots between the tray's facts
  went with it. The `app-provider-popover` board is new; the model and
  effort boards were redrawn as menus, and every board's tray changed.

## 16. The Trace view

The session as a plane of what ran: every turn a frame, every request, call
and wait a typed node, joined by curved edges, time running top to bottom,
the way the conversation scrolls. The trace's model is
[frontends.md](frontends.md#the-trace-of-a-conversation), "The trace of a
conversation"; this section is what the window draws, and, at its end, why it
is drawn so. The trace is the turn reducer's (`agent::turn::trace`,
`Transcript::trace_at` on the window's clock, so a held clock gives fixed
times): its nodes, their cells and edges, the words a card says
(`TraceTurn::words`, `TraceTurn::title`) are the SDK's, and the window only
places and draws them (`views/trace/`).

- **A view of the centre column.** The strip's switch (§7), `⇧⌘T`, the View
  menu's Trace view and the palette's `Sessions › Trace view` put the plane in
  the transcript's place; the same again puts the chat back. The view is the
  session's (each session in the window has its own, and a new one starts on
  the chat), and a cleared conversation goes back to the chat. The live area
  stays under the plane exactly as under the transcript, the question card,
  the live line and the queued messages, and the composer under it (capped at
  760 px and centred in the column, whatever the plane's width, §7),
  so a turn is sent, watched and answered from the plane. An empty session
  shows its welcome on either view; where the pane takes the centre column's
  place (expanded) it does so on either view too.
- **The ground** is `bg` with a dot grid in `line` every 24 px that moves with
  the plane. A drag pans it, begun on empty ground or on a node alike (a fan's
  row is mostly cards): past 4 px the press is a pan, and a press let go
  where it began is a click (on the ground it clears the choice, on a node it
  chooses it). The wheel (a two-finger scroll) pans too; a wheel event that
  moves nothing, the end of a trackpad's gesture, is no pan. The plane is held
  so that some of the session (80 px of it, or a quarter of the view when
  that is less) always stays in view.
- **Frames.** Each turn is a frame, 14 px round, a 1 px dashed border in the
  theme's `trace_frame` (`hint` at 55 % on the dark ground and 70 % on the
  light, where `line` would vanish), and its title inside it at its top left,
  clear of the border, in `Meta` `muted`: `Turn 2 · 18.4s · 41k → 1.1k`,
  `running` in place of the time while it runs, a turn saved without a record
  its number alone. Frames follow each other down the plane, 32 px apart, each centred
  on the spine.
- **Where the plane is.** Opening the view shows the last turn, its top in
  view with the spine in the middle, or the whole session from its top when
  it all fits. The plane then moves by itself only while it follows (from
  opening until the reader pans it, and again when a message is sent) and
  only when a node came that is out of view: it comes up just so far that the
  newest node is in view, at the view's foot, and no further than keeps the
  turn's top (its title) clear of the controls while the newest card is
  whole in view (the frame's room at its foot may pass the view's foot
  then). An event that adds no node, or a
  node that comes in view, never moves it. At a new size it is placed again
  as it was placed (opened, or following); when the column narrows or widens
  under a node chosen (the pane opening beside it), the node stays where it
  was on screen, or comes whole into the safe part of the column when it is
  no longer in it. A search hit opened on the Trace view brings its turn's
  frame into view.
- **The safe part.** Content is placed clear of what is drawn over the
  plane: the one row of its controls at the top (the `Search nodes` field at
  the left, `Fit turn` and the zoom control at the right: 12 px, a control's
  height and 8 px) (`geometry::Safe`). Opening the view, showing a turn (a search hit
  opened, a press on a turn's name on the timeline), Fit, and keeping the node chosen in view (after a click,
  an arrow, a search hit, a step of zoom, the pane opening or closing beside
  the plane) all place within it, so a frame's top, border and title are
  under the controls, never under the field, and the node chosen is whole. A
  pan by hand goes where the reader takes it.
- **The timeline** (`views/trace/timeline.rs`). The view has a strip across
  its top, over the plane and its controls, in the place the conversation
  has its turn rail (§7): the session by time, and how the plane is browsed
  by it. Under two turns it is a ghost, at 45 % and with no window (the
  session is in view), whole again under the pointer, so the reader knows it
  is there before it is needed; with no turn yet it is its lanes alone. It
  is three lanes, `Model`, `Tools` and `Waiting`, each a row as tall as a
  `Meta` line with its 8 px bar in the middle, named in `Meta` `muted` at its
  left (as wide as the Far step's lane names), under a row of the turns'
  names, on `bg` with a `line` rule under it. Your message has no lane: it is
  where a turn's block begins. Every turn is a block along the lanes as wide
  as its share of the time the session's turns ran, the time between turns
  not drawn (6 px stand for it, less on a session of many); a turn is never
  narrower than 28 px, so it stays a place to press, and one saved without a
  clock is a 12 px dashed block in `hint`; a session too long for those sizes
  gets less of each and still fits. A lane's ground in a block is `raised`,
  and its bars are the Far step's (`TraceTurn::lanes`, `views/trace/lanes.rs`):
  a request in two tones split where it began to write, a call in
  `tag_path`, `accent` while it runs, `err` once it failed or was denied, a
  wait in `warn`, a nudge or the machinery a 2 px mark. Bars that would land
  on the same pixels in the same tone are one, so a long session is as many
  elements as the strip is wide. A turn's name is `Turn 3 · 48s`
  (`running` for its time while it runs, a saved turn's number alone), its
  number alone under 64 px; the turn at the middle of the plane's view is in
  `text`, a running one in `accent`, the rest `muted`. A search hit is a 2 px
  `warn` tick over its bar, and the node chosen has a ring around its bars on
  each lane it has bars on: a 2 px `text` border 1 px clear of them, round as
  they are, so it is found at a glance on a long session.
  - **The window** marks the part of the plane in view, from its top under
    the controls to its foot: a 1 px `text` border, 4 px round, on `raised`,
    3 px over and under the lanes, never narrower than 6 px. The plane and
    the strip are joined row by row (`timeline::Map`): each frame's top is
    its block's start and its foot its block's end, and each row of cards
    (and each wait's chip) is the time its nodes ran, from the first to begin
    to the last to end; between two of those points each is read from the
    other along the line through them. At Far, where no card is drawn, the
    frames alone join them.
  - **The pointer.** A press on the track waits for the pointer and gives
    the plane the keyboard; let go where it was pressed (within 3 px) it is a
    click. Dragged from inside the window (bars under it included) it pans
    the plane down the session, stops following, and goes on over the plane
    while it is held; dragged from anywhere else, or anywhere when the whole
    session is in view and the window cannot pan, it marks a span. A click on
    a bar chooses its node as a click on its card does (the pane opens on it
    beside the plane, and the plane brings it into view); a click on the
    ground outside the window clears the span marked and takes the plane
    there, the window centred on it. A press on a turn's name brings its
    frame's top under the controls, stops following and leaves the
    keyboard where it was. The pointer resting on a bar shows a tooltip,
    the node's caption in words (`Run · cargo test -p lulu`, then its facts), the plane's caption being
    for a node in view; anywhere over the track a 1 px `muted` line stands
    across the lanes where it is, so a call lines up with the request above
    it.
  - **A span** (`timeline::Range`) is marked by a drag along the track,
    from where it was pressed to where it is let go, and kept as moments
    (a turn and how far through its clock), so it stays on the same time at
    any width. It is a band in `accent_soft` over the lanes, as tall as the
    window, edged in 2 px of `accent` at its two ends, and its totals stand
    over it in the row of the turns' names, on `bg`, from its left (to its
    right when it lies in the right half): how long lulu worked in it, then
    each lane busy in it (`41s · Model 30s · Tools 9.0s · Waiting 2.2s`, calls
    side by side counted once, a lane not busy left out, `No clock` over
    saved turns alone), then a `×` in `muted` that clears it. Let go, the
    plane brings the span into view at the nearest step of zoom it fits at
    (Near, then Mid, then Far, which takes it whatever its size), in the
    middle of the view, or its top under the controls where it is taller, and
    stops following; the window then lies on the span. The rows outside it
    are not dimmed: the plane stays whole. It goes with `esc` (before the
    pane, the choice and the rest of the plane's ladder, `agent::ladder`'s
    `CanvasRung::Unmark`), its `×`, a click on the track's ground, or a node
    chosen outside it after it was marked; the plane stays where it is.
- **The layout** is the reducer's cells: a row for each step in time (the
  card's height and 48 px for the edge to curve through), the spine down the
  middle for your message, each request and the end, a reply's calls in the
  row under it side by side and centred on the spine, a card and 16 px apart,
  and more than five as one fold card on the spine that counts them
  (`Read · 6 files`). A request's rejected drafts are cards on the spine
  under it, a row each, in the order it streamed them. Its text rides inside
  its card (its first line is the title), as do its thoughts, and a fold's
  calls inside the fold: none is a card of its own. A thought is the
  reasoning of the one call, not a step after it: as a card it read as
  something that happened after the reply, its time as if added to the
  request's, and a thinking model's turn grew twice as long. The request's
  card marks it instead (below), so what the model thought is still on the
  plane, and its words are read on the request's Thinking tab.
- **A card** (`views/trace/node.rs`) is on `surface` in a 1 px `line` border
  with the transcript cards' 10 px radius, 222 px wide at the default text
  size, and every size of it follows the text size (§4). Its first row is the
  kind's tile (24 px, 6 px round, the kind's colour at 14 %, its 14 px icon in
  that colour, §5), the type's word in `Meta` Medium in that colour (`You`,
  `Model`, a call's verb, `Waiting`, `Done`), and at the right end the status
  glyph when there is one to show (the turning ring while it runs, the
  question while it waits, the circled cross when it failed or was denied,
  the pause when it was stopped), else its time in `hint`; the end has
  neither, its tile says how the turn ended. Its second row is the title in
  `text`, one line cut with `…`: your message, the first line of the text a
  request wrote (or, when it wrote none, what it did: `Called 3 tools`), a
  call's target, a path from the session's folder and cut from the left so
  its file's name stays. What qualifies it follows in `muted`, as wide as it
  needs, the title taking the rest: a request's tokens `12k → 96`, a call's
  `212 lines`. A request's model is not on the card (the caption and the
  facts block say it). A request that thought with words has a mark before
  its right end (`views/trace/node.rs`, `NodeWords::thought`): the `sparkles`
  glyph in `ahead` and how long it thought in `hint` (`✦ 508ms  16.5s`); at
  Mid the chip has the glyph alone after its word, and a reader hears it
  after the status or time (`16.5s · thought 508ms`). A rejected draft's card is
  the retry tile in `hint`, `Draft` and why it was sent back. A fold
  card says what went wrong among its calls in `muted` after its count
  (`1 failed · 2 denied`), so a failure is not hidden in it. A 2 px edge down its left side
  says its status: none when done, `accent` while it runs, `warn` while it
  waits on you, `err` once it failed, was denied or was stopped. The colours
  are the kinds' (§5's Trace table): You `text` on `raised`, a request
  `ahead`, text `accent`, a call and a fold `tag_path`, a wait `warn`, a hook
  `hint`, a cut, a shed, a change to the session and a Prompt node
  `chip_paste`, lulu's own message to the model `accent` (lulu speaking, as
  the answer is), what could not be placed `hint`. A reader of the plane hears each card's type and
  title, and its status or time, in the SDK's words (`NodeStatus::words`).
- **Edges** are painted (`views/trace/ground.rs`): a cubic from a card's out
  port, the middle of its bottom edge, to the next card's in port, the middle
  of its top edge, upright at both ends, 1 px in `hint` at 55 % (the theme's
  `trace_edge`). The ports are 6 px rings in the same colour on the ground,
  where an edge leaves or comes in. The edge into a node that runs is dashed
  in `accent`, and the dash moves on 2 px with each tick of the window (80 ms,
  §5), not on a frame of its own; on a held clock it stands still. The plane
  learns its own size as it is drawn, and asks for one more frame when that
  size changed, once, so that it is placed at it.
- **Waits** are one small `warn` node on the edge into the call they held
  (into the fold, when the call is folded), one to an edge however many: the
  question's glyph and how long the turn stood waiting on you (`3.1s`), or,
  for several, how many and their total (`6 waits · 12.4s`,
  `present::waited`), on `warn`'s tint with a `warn` rim, so a wait reads as
  a stop on the way and not as work; the frame and the plane are wide enough
  for it. **A hook** that ran long and **a cut** (a compaction, a prompt cut)
  are quiet chips aside the row they happened in, right of its cards: the
  kind's icon and its words in `muted`. A saved turn read back from its
  record is drawn as it ran. A turn saved without a record is a frame of your
  message and the answer, and one quiet row over each run of such frames says
  `present::UNRECORDED`, as the transcript does (`Plane::notices`). **A nudge**, lulu's own
  message to the model to make it go on (a reply cut at the length limit, a
  call written as text, an action announced and not made, an empty reply,
  the gathering notice, the note that earlier reads were left out of a
  request; or the same request sent again after a broken stream), sits on the spine between the request that prompted it and the
  next, in the SDK's words (`Lulu asked again`, and why: `Announced an
  action, made no call`); its page says why and what lulu sent, as the model
  was sent it. A draft a capability sent back keeps its own node and is not
  a nudge too. **A change to the session** (the model, the mode, the effort,
  the thinking switch, the profile, a default the session kept, the tools a
  rebuild added, removed or changed) is a Setting chip aside the row it
  happened in while a turn runs; **a change between turns is drawn after the
  turn it followed**, after its end inside its frame, a card a row joined to
  nothing, so nothing moves when the next turn begins; before the session's
  first turn it sits above that turn's message. Its page says was and is.
  **What a request was shed of** to fit the window is a Context chip aside
  that request's row (`Shed 2 old tool results`, `6.1k freed`), its page the
  results, the tokens and the calls; a compaction's page says the model call
  that wrote its summary (its model, its time, its tokens). A shed is said
  the first time a request goes without a result, not on every request that
  sheds the carried conversation again, and a shed or a cut is a moment: its
  page has no status or time of its own. **Your own
  `!cmd`** is a Run aside the row it ended in, or after the turn's end when
  it ran between turns, and so is a revert or a commit the Changes tab ran; it opens its step once its row is in the
  conversation, and a page of its own before (or when it was skipped). These
  reach the window's reducer alone, so the session's record does not hold
  them and a turn read back from it has no node for them (`sessions.md`).
  **What the trace could not place** (a call's end with no start, text before
  any request, a turn's event with no turn open) is counted in one quiet
  `circle-dashed` chip aside the turn's last row, `2 events could not be
  placed`, the kinds on its page: nothing is dropped in silence. **A Prompt node** sits on
  the spine just before the request it was sent with, where what that
  request was sent differs from the request before it: the conversation's
  first (`Initial system prompt`), then only when the system prompt, the tool
  set or a block added to the system prompt changed, its title naming what
  (`System prompt and tools updated`, `Tools updated`, `Context updated`),
  its card what in numbers (`1 line · −1 tool`; the first `4.2k · 24
  tools`). The blocks added at a request's end change on most requests and
  make no node: the request's page lists them. Its caption says what changed
  and since which request, never a payload. It draws no bar at Far.
- **Choosing.** The pointer raises a card's border to `hint`. A click chooses
  it: its border and its ports take its kind's colour and the edges touching
  it are brighter (`muted`). A hook or a cut aside its row is chosen the same
  way. Choosing opens the node in the pane's Steps tab (§14), beside the
  plane, and the plane keeps the keyboard: a call opens its step; a request,
  your message, a fold, a wait, a hook or a cut and a saved answer open a
  page of their own (below); the end opens the turn's page. At
  Far a click on a turn's block chooses the turn and opens the turn's page,
  and a double click on it, or `enter`, fits it, at every width. The second
  click of a double click on a node does nothing, since the plane narrowed
  under it. Where the pane would take the centre column's place (it
  is expanded) a click on a node only chooses, and shows its caption
  at once (a click on a block at Far chooses its turn and shows the turn's
  caption); a double click on a node, or `enter`, opens the pane in the
  plane's place, with the keyboard, and closing it gives the keyboard back to
  the plane. A hook or a cut aside its row is chosen, captioned and walked
  by the arrows as a card is. A node chosen that is no longer drawn gives way
  to the card it now rides in (its call folded when a sixth came: the fold),
  and one taken back is no longer chosen; its caption goes with it.
- **One walk, one selection.** The places a reader can land on are one
  sequence, the walk (`TraceTurn::walk`, the SDK's): your message; a Prompt
  node just before its request; each request, then its rejected drafts, each
  a card under it (its thoughts ride in it and are no stops); a reply's calls left to right, a wait just before the call it
  held; a fold, then each call it holds; a nudge where it is drawn; the
  hooks, cuts, sheds, changes and your own runs of a row after its cards;
  the end; then what happened after it, before the next turn, and what could
  not be placed. A call is known by its turn, its id and how many of the
  turn's calls had that id before it (`CallRef`): an engine that names its
  calls `call_0`, `call_1` in every reply never has a press, the walk, the
  pane or a row of the conversation land on another turn's call. A request's text and its thoughts are read on its page and are no
  stops of their own, and a turn saved without a record is its two nodes. The node the plane has chosen and the stop the
  pane shows are one selection, set in one place (`Workspace::choose_stop`)
  by a press on the plane, its arrows, `enter`, a search hit, a row of the
  conversation or of a page, and the pane's previous and next: the plane
  chooses the card drawn for the stop and brings it into the safe part, and
  the timeline names its turn in `text` once the plane has brought it to
  the middle of the view. A stop with no card of its own (a call in
  its fold, a draft's piece carried on into the next request) has its card
  chosen and the caption beside it names the stop itself, so the reader
  sees which part of the card the pane is on. A step opened on the chat is
  chosen too, and comes into view when the Trace view is put on; the chat
  keeps the pane's stop when the view goes back. Clearing the choice (`esc`,
  a click on the ground) leaves the pane as it is, and the pane opening on
  its stop again chooses it again. A step the trace has no node for (your
  own `!cmd`, a thought opened on the chat) stands right after the stop of
  the step before it in its turn, else after the turn's message; a page the
  walk does not hold (a running turn's, a node that is gone) stands after
  its turn's stops: previous and next go to the stops around them.
- **Reading a node.** The Steps tab is the inspector: there is no other. Over
  a step, whether it was opened from the plane or from the conversation, its
  Details say what the trace knows of it (`TraceTurn::facts`, the SDK's):
  its status, when it started by the clock
  (`15:44:49`; on a held clock the held moment), how long it took, how long
  it waited on you and your answer (`3.1s, allowed`, or `allowed for this
  session`, or `denied`, in `warn`), what an allow for this session covers
  from then on (`Allowed from then on`, `cargo test`), each reason the gate
  found it risky (`Risk`, `deletes your home directory · ~`, in `warn`), the
  request it belongs to and the size of its result, two facts to a row and a long one
  (a model's name) on a row of its own. A node that is no step opens a page
  in the tab's place of a step (`StepKey::Node`, `StepKey::Turn`), with its
  word, its title and `turn N` on the rule: a request's page has its facts
  (`TraceTurn::request_facts`: its model, how its stream ended, when it
  started, how long it took, its tokens in and out or `not reported`, the share
  its cache read or `not reported`, its first token, its thought, the reason it
  stopped, and, when its stream broke during a call, the server's error code and
  message and the calls it delivered) and
  then its reply whole (`Transcript::request_text`), or, when it wrote none,
  `Calls it made`, a row a call that opens its step; when it thought with
  words, a Thinking tab after Reply holds the thought whole
  (`Transcript::request_thought`, `PageTab::request`), searched as a text is; a fold's page lists its
  calls the same way; a wait's page its facts (how long it waited and your
  answer) and `The call it held`, a row that opens its step; your message's
  page and a saved answer's hold their text whole; a hook's and a cut's their
  facts; a nudge's its facts and what lulu sent; a change's was and is; a
  call a hook rewrote says so in its facts, with what the model sent and
  what ran; a Prompt node's page its facts (since which request, the system
  prompt's size and the lines that changed, the tools offered and those
  added, removed and changed by name, the blocks and whose changed, the
  reasoning and the tool choice) and four views under them as tabs, the one
  shown underlined in `chip_paste`: **Diff** (the system prompt line by line,
  the tools by name a line each and a changed tool whole, each block that
  changed, each part under its title, drawn as a step's whole diff is),
  **System prompt** (whole), **Tools** (each tool a row that folds: its
  name in bold and, folded, the first line of its description in `muted`; a
  press opens it on its description and its schema laid out in `muted`, and
  the pane keeps it open on the next Prompt node; the tools of one MCP
  server under a heading that names it and counts them, `lulu-chrome · 32
  tools`, the built-in ones under `Built in`, each heading with `Expand all`
  or `Fold all`; a search match is never folded away: the tool it is in
  opens; `PageRead::folds`, `PageRead::groups`) and **Context** (the blocks added to the
  system prompt, each under who added it and its size); the first Prompt
  node has nothing to compare with and shows no Diff. A request's page has,
  under its facts, `Sent with this request`: its system prompt, its tools and
  its blocks, each `changed here` or `unchanged since turn 1 · request 2`,
  in `chip_paste` and pressed to open the Prompt node that says it changed
  (through the one selection); its reasoning, max tokens, tool choice and
  what was added at its end with its size; then two tabs, **Reply** (its
  text or its calls, as before) and **Context for this request** (the blocks
  at its end whole, each under who added it). The tab shown is kept from one
  page of the kind to the next. Search and `y` act on the view shown. What
  the conversation no longer keeps (`KEPT_BYTES`, 8 MiB of versions, the
  least recently referred to going first) is said plainly, `Not kept: …`,
  never shown as another version; the turn's page (the end, or
  a block at Far) the turn's facts and `Where the time went`, a bar for the
  model, the tools (calls side by side counted once) and waiting on you, each
  its share and its time (`TraceTurn::shares`). A page is a stop of the walk
  as a step is, and its rule says where it is (`3 of 10 · turn 1`). A page
  with a text is searched and copied as a step is; one with
  none leaves the search field off and copy inert, and `/` and `y` do
  nothing there. The facts block never breaks a word: its name column is
  as wide as its longest name, a value's box is never narrower than its
  widest word, two facts share a row only when every short value fits whole
  in half of it (else one to a row), a long value (a model's name) and a fact
  left alone take a row of their own, and a value longer than the row wraps
  at its spaces. A single word wider than the whole row (a model's id such as
  `mlx-community/Qwen3-30B-A3B-4bit` in a narrow pane, a run of text with no
  space) breaks by character as the last resort, and no value ever reaches
  past the pane; from a 320 px pane at 17 px text to a 760 px pane at 13 px.
- **Sections** (`views/pane/sections.rs`). What sits over a step or a page
  is in sections, each under a header: Details (the facts), a section for
  each fact that is a long list, `Where the time went`, `Sent with this
  request`. A header is the fold's chevron, its title in `muted`, what it
  holds in `hint` (a list's count and its server, `32 tools · lulu-chrome`)
  and at its right end a copy button that puts the section on the clipboard
  as text (a list a name a line) and says so under the content; a press on
  the header folds the section or opens it, and the pane keeps the fold from
  one step to the next. The sections sit in one box that scrolls and never
  takes more than half the window's height, so what the step or the page
  holds keeps the rest. A list too long for its fact's line (more than three
  items, or more than 48 characters: tools added, removed or changed, the
  blocks of a Prompt node, the calls a nudge discarded or a shed cut;
  `Fact::items`) is counted on its line (`32 tools`) and listed in its own
  section a row an item in the code face, the prefix its items share said
  once over them (`mcp__lulu-chrome__` and how many, `list_groups`) and each
  item after a `…`; the first eight, then `Show all 32`. The type's tile
  and word are the head's, on the rule, and the Details do not repeat them.
  What a step or a page holds sits in a box that holds still: its content
  scrolls inside it under a scrollbar (the sections' box has one too), and a
  copy button in its top right corner (`pane-content-copy`) copies the view
  shown whole, folded tools included, as `y` does.
- **The caption.** A pointer at rest on a card, a chip, a wait, an aside or a
  block at Far for 350 ms, or the keyboard arriving on it, shows a small card
  beside it (`views/trace/caption.rs`): on `surface` in a `hint` border, the
  type's tile and word, the title wrapped to two lines at most and cut with
  `…` past them, and up to four facts, each value on one line cut with `…`
  (a list counted, `Added: 32 tools`, never listed)
  (`TraceTurn::caption`): a request's time, tokens in and out, cache read and
  thought (while it runs, its time so far and its thought: the rest comes
  with its end); a call's status, time, result and the time it waited on
  you; your message's time of day (`not kept` for a turn saved without a
  record); the end's
  time and tokens; a turn's block its status, time and tokens. It holds no
  payload. It sits to the node's right, to its left when there is no room,
  under it on a narrow plane and over it when there is no room under it
  either, never over its node and never out of the safe part
  (`geometry::caption_at`); it is drawn over everything and takes no press
  and no hover of its own. It goes on a press, a pan, a step of zoom or Fit,
  when its node is opened, and when its node leaves the view (the plane
  following its turn on); one the pointer put up goes when the pointer
  leaves, and a pointer that leaves before the 350 ms are over shows none.
  One a key or a search hit put up stays when a key makes the resting
  pointer seem to leave.
- **Search.** The plane's `Search nodes` field sits at its top left, clear of
  the zoom control, and takes no press of the plane's; `/` gives
  it the keyboard. It finds nodes by their title and their type's word,
  ignoring case (`TraceTurn::find`, a folded call found as its fold, a
  thought as the request it rides in), in reading order; typing goes to the first,
  `enter` to the next (the last round to the first), each chosen, in view and
  with its caption (and shown in the pane when it is open beside the
  plane), `N of M` at the field's end. At Far a hit marks its turn,
  whose block comes into view with the turn's caption. The hits are found
  once for the words typed and again only when the trace is read again. The
  field sits in the row of controls over the safe part, so a frame placed by
  the view (opening, Fit, a turn shown) has its title under it, never
  behind it. While it has the keyboard
  every key is typing; `esc` clears it and gives the keyboard back to the
  plane. The Steps tab's own search stays the step's.
- **Live.** While a turn runs the plane is drawn again with the reducer at each
  event and each tick, as the transcript is, and follows the newest node as
  above. When the reader has moved the plane and the newest node is out of
  view, a `Follow` chip sits at the plane's foot, in the middle (a pill on
  `surface` in a `line` border, its word in `muted`); a press on it brings the
  newest node into view, the spine in the middle, and the plane follows again.
  It goes once the plane follows, and is never there while no turn runs.
- **Zoom in three steps.** Zoom snaps between Near, Mid and Far, with no glide
  and nothing drawn on a frame of its own; each step is a set of sizes
  (`geometry::Metrics::at`, every one from the type and space scales, so each
  step grows with the text) and a design of the node. **Near** is the card
  above. At **Mid** a node is a chip one control high (28 px at the default
  text size), nine of the chrome's letters wide: its kind's tile and its type's
  word in its kind's colour, its ports and its status edge, no title and no
  time (a reader still hears its title and its status); rows are 24 px apart
  and a fan's chips 12 px, so a whole turn fits a window. A wait is the
  question's glyph alone on its edge, a hook or a cut its icon alone. At
  **Far** a turn has no nodes and no edges: its frame is one block on
  `surface` in a solid `line` border, every turn's the same size (twenty-six of
  the chrome's letters wide), with the turn's title at its top left and four
  lanes under it, `You`, `Model`, `Tools` and `Waiting`, each a label in
  `hint` and a track on `raised`. Every node is a bar in its lane against the
  turn's own clock (`TraceTurn::lanes`, the SDK's): your message a mark at the
  start in `muted`; a request two tones of `ahead`, the lighter
  (`trace_thinking`, `ahead` at 45 %) until it began to write (its first text,
  or when it wrote none the end of its last thought) and the full colour
  after; a call from when it ran to its end in `tag_path`, `accent` while it
  runs, `err` once it failed or was denied, `hint` when it was stopped; a
  wait on you in `warn`. A bar is never thinner than 2 px and never leaves its
  track, and the longer bars of a lane are drawn first, so a short call that
  began with a long one shows over it (of two as long, a failed or running
  one is on top). The block of a turn saved without a record is the mark and
  one bar, its answer, across the lane. The quiet row over each run of such
  turns stays one row over it at every step.
- **Changing step keeps the reader's place.** The turn at the middle of the
  view stays there, at the same share of its height, the spine back in the
  middle; a pinch or the wheel keeps the turn under the pointer under it
  instead. A node chosen comes just inside the view at Near and Mid. When the
  whole session fits the view at the new step, it is shown whole, from its
  top.
- **The zoom control and Fit** sit at the plane's top right: a
  box on `surface` in a `line` border holding `−`, the step's name and `+`
  (`−` inert at Far and `+` at Near, drawn in `line`), and `Fit turn` to its
  left in the same row, as high, 8 px apart: one row of controls, which the
  safe part keeps clear of, with the `Search nodes` field at the row's left.
  The field is as wide as a caption and gives up width first when the plane
  is too narrow for it and the controls in one row, down to nine of the
  chrome's letters; under that it keeps those and the controls sit over its
  end. Their tooltips name them (`Zoom out`, `Zoom in`), never a key. Fit
  takes the turn of the node chosen (or the turn chosen at Far, else the turn
  at the middle of the view) to Near when its whole frame fits the view less
  76 px at each side (`geometry::fit_room`), else to Mid, fitting or not (Far draws
  no node, so Fit never goes there), and puts it in the middle of the view, or
  its top in view when it is taller. A press on the control is never a press
  on the plane.
- **Pinch and `⌘` with the wheel** step the zoom, about the pointer's turn. A
  pinch steps each time it has gone a fifth larger or smaller, nothing
  carried past the step. A throw of the wheel with `⌘` held steps once, when
  it has gone 60 px: the rest of the throw and a trackpad's momentum are no
  more steps, and a throw that stopped short is forgotten when it pauses
  (250 ms), a new one begins or `⌘` is let go. A gesture that turns back
  starts again. Without `⌘` the wheel pans.
- **Keys.** A press on the plane (on its ground, a card, a block at Far or a
  control) gives it the keyboard (its own key context, `Trace`), except while
  a question waits: the question card keeps the keyboard, so its letters
  still answer, and the press still pans, chooses and steps. A press on the
  timeline's track gives the plane the keyboard too; a press on a turn's
  name there leaves the keyboard where it was.
  With the keyboard, `=` (or `+`) is a step nearer, `-` a step farther, `0`
  is Fit, `/` is the search (above), and `⌘=`, `⌘−` and `⌘0` stay the
  window's text size (a key with `⌘`, `⌃` or `⌥` is never the plane's).
  `↑↓` move along the turn, row by row,
  to the card nearest across (from the spine into a fan, its middle call; of
  four, the left of the middle two), past a turn's end into the next turn's
  first row and back; `←→` along a row, its asides last; at Far `↑↓` go from
  turn to turn. A wait sits between two rows on the edge into its card: `↑`
  from that card goes onto it, `←→` along the waits of its chip, `↓` back
  onto the card. With nothing chosen the first arrow chooses the card nearest
  the view's middle. The node chosen by a key comes just inside the view and
  shows its caption; with the pane open beside the plane on its Steps tab,
  the pane shows it at once, and with the pane closed, on Changes or Files
  (where the stop is what Steps shows when the reader goes back to it), or
  where it would take the plane's place, the key only chooses. At Far `↑↓`
  choose a turn as a click on its block does: its end is the stop chosen,
  and a turn that runs, having none, is chosen with its page. `enter` opens the stop chosen as a click does (at Far it fits the
  turn chosen, as a double click on its block does). `esc` walks the
  plane's ladder (`agent::ladder::canvas`): the pane closes if it is open,
  else the choice is cleared, else the conversation's ladder answers (a
  question with its safe choice, a turn that runs stops), else the chat
  comes back. Help lists them under Trace view (§6).
- **Far.** A click on a turn's block chooses that turn, and opens the turn's
  page in the pane beside the plane: its border is `accent` (the pointer
  raises the others' to `hint`). A double click on it,
  or `enter` with it chosen, is Fit on that turn. A node chosen before going
  to Far stays chosen, and its turn's block is the one marked.
- **No turn rail.** The timeline (above) takes its place on the plane: the
  turn whose frame holds the middle of the view is the one it names in
  `text` (the frame there, or the nearer across a gap: `Plane::frame_at`, as
  the zoom's anchor finds it), and it is drawn at every zoom step. The zoom
  control and the `Follow` chip cover what is under them: a card there
  neither shows the pointer nor takes a press, and the wheel still reaches
  the plane.
- **What it costs.** Only the Trace view reads the whole trace; the transcript
  pays nothing for it, and a session on the chat with the pane on a step reads
  the one turn of that step for its facts (once, when the turn has ended). A turn that ended is read once
  (`Transcript::trace_turn_at`, one turn without the others) and kept, and
  laid out once at each step (`geometry::lay_out_turn`, at its own top) and
  kept, the layouts of the last three sizes with it, so a step back and forth
  reads nothing again; the turn that runs is read and laid out again at each
  event and each tick, and the turns are stacked down the plane
  (`geometry::assemble`, which notes which cards, edges and small nodes are
  each frame's). Only what is on screen is built (`Plane::shown`): the frames
  that meet the view (with 64 px to spare) are found by where they are down
  the plane, and in them only the cards, chips and asides that meet it are
  elements and only the edges that cross it are painted, with their ports.
  The screenshot suite measures a turn of three hundred nodes
  (`three_hundred_nodes`), forty turns of thirty nodes as the reader pans
  (`forty_turns_idle`) and with a forty-first running
  (`a_running_turn_after_forty`): each checks that the cards built are the
  ones on screen, a few dozen at most, and that a frame stays under a
  ceiling, the timeline drawn with it (a turn's lanes are read again only
  when the turn changed, and bars that land on the same pixels are drawn
  once). Its tests (`reading_a_node`) open each kind from the plane, walk
  the keys, the ladder of `esc` and the search, and show the caption after a
  rest. `one_walk_one_selection` and `every_way_in_keeps_one_selection`
  (`-- walk` runs them alone) check that the pane's stop and the plane's
  choice stay the same after a press, a double click with the pane expanded,
  the pane's previous and next (across turns, onto a wait and past a thought,
  from a step and a page the walk does not hold), the plane's arrows at Near
  and at Far with the pane beside, closed and on Changes, `enter`, a search
  hit, a row of a page, a step opened on the chat, a call folding under the
  pane, and `⇧⌘O` after the choice was cleared; `/expand` on your own
  `!cmd`. `the_facts_never_break_a_word` checks on a long model id and a
  name with no space, at both ends of the pane's widths and text sizes,
  that every value ends inside the pane and that a word that fits the row
  is never narrower than its box.
- **Why it is drawn so.**
  - *A mode of the centre column*, not a block inside the conversation (a plane
    that pans inside a list that scrolls fights it) and not a pane tab (the
    pane is 320 to 760 px, and it is where a node is read). The strip's switch
    names its parts `Chat` and `Trace`: `Chat` and not `Conversation`, so the
    title keeps its room; `Trace` and not `Graph`, since it names what is shown,
    what ran, and not how it is drawn.
  - *Time runs top to bottom on one plane for the whole session*, the way the
    conversation scrolls, so the two views of a session read in one direction;
    a card keeps its width and a turn grows the way a window scrolls. Left to
    right would make a long turn very wide, set a card's title against its
    neighbours' and scroll the plane against the conversation.
  - *Nodes stay where the layout puts them*: the layout is a rule, with no graph
    library and no solver, and the reader does not drag a node, since a layout
    moved by hand would have to be kept per session and defended against every
    new event of a live turn. A free graph (a force layout, nodes dragged
    anywhere) would throw away the one thing a turn has, its order.
  - *Zoom is in three steps* because GPUI scales no element tree: a free zoom
    would mean painting every card and its text by hand and losing focus,
    selection and the tests. Three node designs at one scale each need none of
    that.
  - *Lanes are the Far step*, not a view of their own: lanes alone are good at
    time and poor at what a node is. A column of cards with no plane reads well
    and is no sense of the session as a place; an outline with a time band is
    too near what the transcript already is to be worth a switch.
  - *The trace is a typed read of the reducer*, not of the telemetry spans
    ([frontends.md](frontends.md#the-trace-of-a-conversation) says why).
  - *Not built, on purpose*: a trace in the TUI or ACP (the read is in the SDK,
    neither is asked for), a cost in money (lulu's models are mostly local;
    tokens and time are the units), a comparison of two turns or sessions and
    an export (MLflow does both through `/telemetry`), and any editing: the
    plane is a picture of what ran, and no node is added, rewired or run again
    from it.

## Sources of the sessions sidebar

What #533 read before deciding how the sidebar lists sessions, archives them and
gives one a worktree (the design proposal that listed it was folded into §7 and
§13 and deleted with #538). Where the peers went wrong, so lulu need not: Codex
lost worktree threads from the project-grouped view for months (a thread in a
worktree is a thread of its project, and is listed under it, §7); the Claude app
detaches a pinned session from its project, and users ask for it back (so
a row in lulu's Pinned section names its project; #539 decided pin: yes);
Zed's history was once cut loose from its projects.

- Codex app: [overview](https://developers.openai.com/codex/app), [projects
  and chats](https://learn.chatgpt.com/docs/projects), [changelog](https://developers.openai.com/codex/changelog)
  (Activity view 2026-07-30, Unread chats 2026-06-11, collapsible sections
  2026-04-20, archive all in a project 2026-03-24, worktree handoff and
  cleanup 2026-02-27 to 2026-03-03, PR badges 2026-02-27); worktree threads
  lost from the project view: openai/codex [#10522](https://github.com/openai/codex/issues/10522),
  [#25119](https://github.com/openai/codex/issues/25119), [#26875](https://github.com/openai/codex/issues/26875);
  sort within projects only [#31836](https://upd.dev/openai/codex/issues/31836).
- Claude app: [desktop docs](https://code.claude.com/docs/en/desktop)
  (sessions, split view, worktrees, group and sort, archive); the sidebar's
  own sections and views as this session reads them (Pinned, Routines,
  Sessions; group by date, project, state, custom; sort by recency, name,
  created; status active, archived); requests anthropics/claude-code
  [#98957](https://github.com/anthropics/claude-code/issues/98957) (a running
  section as a mirror), [#70104](https://github.com/anthropics/claude-code/issues/70104),
  [#101671](https://github.com/anthropics/claude-code/issues/101671) (pins
  and group order).
- Zed: [agent panel](https://zed.dev/docs/ai/agent-panel), [parallel agents](https://zed.dev/docs/ai/parallel-agents);
  history cut from projects zed-industries/zed [#55005](https://github.com/zed-industries/zed/issues/55005).
- Conductor: [docs](https://conductor.build/docs), [projects and branches](https://conductor.build/docs/concepts/projects-and-branches),
  [workflow](https://conductor.build/docs/concepts/workflow), [changelog](https://conductor.build/changelog)
  (Pinned 2025-12-05, Mark as unread 2025-12-13, Project status 2026-02-11,
  Group by repo 2026-02-12, Better archiving 2026-02-03, New sidebar
  2026-03-24).
- Cursor: [Agents Window](https://cursor.com/docs/agent/agents-window),
  [the 2.0 parallel agents](https://alternativeto.net/news/2025/10/cursor-2-0-introduces-composer-its-first-coding-model-and-parallel-agent-workflows).
