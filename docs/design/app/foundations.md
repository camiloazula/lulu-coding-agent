# Foundations: goals, principles, tokens and icons

Part of [the app design](../app.md).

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
the TUI). `theme::Tokens` holds a field for each token of this table, by its
name, so it is wider than the code standard's 20 fields on purpose: the
`wide-struct` limit keeps its row at its count, 29, and it cannot grow past
its count (`ratchet::KEPT`).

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
ground, and `presets.rs` reads both values from `theme/brand_colours.rs`, where the
mark's colours are named). It is drawn as three stacked
one-colour layers in one box (`views/brand.rs`; the drawings are
`assets/brand/mark-outline.svg`, `mark-body.svg` and `mark-eyes.svg`; they
share one tight view box and so one aspect, 560 × 440), each tinted by a
colour of `theme::brand_colours::BrandColours`, so it follows the set. Two looks, by where it
is:

| Look | Outline | Body | Eyes | Where |
|---|---|---|---|---|
| Outlined, dark set | orange | orange 15 % over the ground (the icon's brown, `#3a2218`, on its tile) | orange | the welcome (§9.16) |
| Outlined, light set | orange | orange | ink (`#161719`) | the welcome (§9.16) |
| Icon | as the dark set, on the tile `#161719`, in either set | | | About (§10) |

The running line's critter is not this drawing but the same shapes drawn
solid and moving, a scene for each phase of a turn (§5): it is drawn by
`views/run_line/live_mark.rs` from the motion in `src/scene/`, in the four colours of
`theme::brand_colours::Cast` (the brand's orange; the line's ground, in which the eyes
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
  slots (`theme::TextRole`), each a size with its line; a view asks for a slot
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
  under the text it sits in and never under 12 (`TextRole::code_size_at`); that the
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
  14, never under 12 (`TextRole::size_at`). Its line is 2 px longer for each pixel
  the text grew and 2 px shorter for each it shrank (`TextRole::line_at`), so a
  slot held at the floor keeps its line. Code is one pixel under the text it
  sits in and never under 12 (`TextRole::code_size_at`). The rem, which sizes the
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
  and some fixed widths do not follow the size.
- **Focus**: the one box that has the keyboard draws its border in `hint`;
  every other box `line`. Accent never borders a box. The question card's
  `warn` border and a notification's asks for attention and is not focus.
- **Radius**: 10 px on the composer, cards, popovers, the palette and a
  notification; 8 px on a diff block; 16 px on a starter chip; 6 px on buttons; 4 px
  on rows and inputs; 3 px on keys and thumbnails. The colour pill of Settings ›
  Appearance (§10) is round-ended, its ends half its height. Shadow only under a
  popover, the palette and a notification. Buttons are 28 px tall at the default text size (`space::control(size)`).
- **Theme**: the window's look is one value, `theme::AppearanceLook`: a colour preset, the person's adjustments to its colours in each colour mode, the font, and the text size (Text size, above; not a colour, so a preset, a reset and an import never change it). It is saved as `app.appearance` in the config (`sdk/config/src/schema/app.rs`, beside `app.editor`; a project's config cannot set it), and an unset look writes nothing. The colour mode is `ui.theme: auto | dark | light`, the setting the terminal reads too. `auto` follows the system, live (`theme::follow_system`, from the window's appearance observer), and `dark` and `light` stay what they are. Settings › Appearance changes all of it: each change is one `AppearanceLook` put in force in every window at once (`theme::apply`) and saved, and the saved look is put in force at start, before the colour mode is chosen.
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
- **What the tests hold**: in every set, each colour role keeps its hue band: `ok` 70–120°, `warn` 30–50°, `err` and `mode_bypass` 340–12° (across red), `ahead` 245–275°, `mode_manual` 65–120°, `mode_auto` 200–230°, `tag_path` 200–235°, `chip_image` 15–35°, `chip_paste` 165–190°, and Lulu's accent 10–30°. `text`, `muted`, `hint` and `line` keep their order of contrast from the ground, and `sunk`, `bg` and `surface` rise in lightness. `text` is 7:1 or more on `bg`; `muted` and `accent` 4.5:1 or more on `bg` and on `surface`; each status colour 3:1 or more on both. A seeded run over random and edge-case adjustments, for every preset and mode, holds the same floors for each adjustment the rules accept. The default look is the Lulu tables exactly. Three more things are drawn and checked: `tests/screenshots/theme.rs` reads the pixels the boards draw for each preset (the sidebar, transcript, composer and send button are `sunk`, `bg`, `surface` and `accent`), and the Working and States boards check, in each theme, that a done step is `ok`, the running ring `accent`, the thought and the queued row `hint`, the bypass mode, a failed problem and a failed run `mode_bypass` and `err`, and the Sidebar board that a session's git icon is `hint`, `warn` or `ahead` as its folder is clean, changed or ahead and that the light on a running title is `glint`. Every board of §11 is a reference in both. A colour is made in the theme module only: a guard in `theme/tests/guards.rs` flags each constructor in any other source file, gradients included (`linear_gradient(` and `linear_color_stop(`), so the colour picker's ramps are made in `theme/colour_model.rs`. Every element has the same role in both sets: a token is a role, never a colour, so a view names the token and the theme picks the value; `theme.rs` names each token as a `Role` (so `mode_bypass` and `err`, both red, stay two roles). The system's change reaches the window through `theme::watch_system` (the window's appearance observer, then `follow_system` and a redraw); gpui offers no way to raise that platform event in a headless window, so the test calls `follow_system` and `choose` directly and the observer itself is untested.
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
icon (what an icon-only button does; the button paints it) or a `PageIcon` icon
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
  middle, not on the box (`transcript::live::mark_box`; a test reads the
  mark's size and middle on the Working board). The phase's word comes after
  it, 10 px on, as before.
- **The scenes** (`src/scene/scenes.rs` and `src/scene/scenes/`, one for each `Phase`; each is flat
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
  (`scene::Prop::for_verb`; a test pins that every verb of `ToolIdentity`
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
  is laid out, `SessionView::live_slot`, and takes it away as it is drawn again;
  a box laid out somewhere other than where the critter was last painted asks
  the view to paint again),
  so a frame of the critter draws it and the shell around it and never the
  session. It asks for the next frame by the running line's rule
  (`run_line::moves` over a `Motion`: a turn runs in the session in front of
  the active window, on a moving clock, with no less motion asked for). A held clock, less motion
  asked for (`App::reduce_motion`, which the ring does not honour and the
  critter does) and a window behind another draw the scene's one **still
  frame** instead (the position `Scene::rest` names: Reading 0.12, Thinking
  0.72, Writing 0.42, Calling 0.75, Running 0.27, Compacting 0.6, Hook 0.3,
  Working 0.125) and ask for none; a question takes the line's place and the
  critter with it. The body is always the brand's orange, the eyes cut out in
  the row's ground (`bg`), props in `text` and furniture in `muted`, so it reads
  in every preset, light and dark.
- **The ring turns with the window's tick**, not with an animation of its
  own: one turn in eight ticks of 80 ms (`Ticker::tick`, as the TUI's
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
  system). Measured headless on a debug build, with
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
  the display's rate while a turn runs in front.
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
  session row's own (the table above): `Chrome::More`, `Delete`, `Folder`,
  `FolderOpen` and `PaneToggle` (Trash, Folder and FolderOpen, the open folder of a project's header, are added in `assets.rs`), the
  window corner's (§7): `Chrome::OpenWorkspace` (a folder with a plus),
  `Settings` (a gear) and `Help` (a badge with a question mark, apart from the
  circled one that waits on you), Lucide's `folder-plus`, `settings` and
  `badge-question-mark`, added in `assets.rs`, and the
  archive's: `Chrome::Archive` (a box), `Restore` (the box with an arrow
  out of it), `Back` (a left arrow, the Archived view's way back), `View` (the
  view menu's sliders, at the right of the search) and `Checked` (the view in
  use, in that menu) and `Time` (By time's calendar, in that menu; Lucide's, added in `assets.rs`), and the
  pin's: `Chrome::Pin` (a pin: the Pinned section's heading and the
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
  its Settings section's icon (`PageIcon`, `user-round`), the same meaning; the provider and the
  model take the fold's down chevron, as the strip's title does, to say a
  press opens a menu, and a provider that does not work takes
  `Glyph::Faulty` (the circled `!` in `err`), as an MCP server that failed
  does.
  The Add menu's (§9.1): `Chrome::Attach` (a paperclip, Lucide's
  `paperclip`, added in `assets.rs`) for Add files or photos; Add folder
  takes `Chrome::Folder`, Slash commands the Commands section's slash in a
  square, Skills the Skills section's scroll and Plugins the Plugins section's
  piece (`PageIcon`, the same meanings), and a submenu's chevron is the fold's `▸`.
  A secret's box (§9 "The Settings sheet"): `Chrome::Reveal` (an eye,
  Lucide's `eye`, gpui-kit's own) shows what was typed and
  `Chrome::Conceal` (the eye struck through, `eye-off`) masks it again.
  The tick in a checked box is 10 px.
- **A section of the Settings or Help sheet** has an icon before its name in
  the section list, `icons::PageIcon` (the shape of what the section holds; each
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
  `icons::TraceNodeKind`, in a tile of the kind's colour at 14 % (`Tokens::tile_fill`;
  your message's tile is `raised`), the icon in that colour. Where the window
  already has a shape for the same meaning the kind takes it from the glyph or
  the section that owns it (`TraceNodeKind::owner`), so no shape gains a second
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
