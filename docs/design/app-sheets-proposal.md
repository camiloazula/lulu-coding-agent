# Settings and Help as sheets: a proposal

A proposal, not a spec. It reads the Settings and Help windows as they are
built (`app.md` §9 "The Settings window" and §10), sets them beside the Claude
app's settings, and says what lulu should do instead. When a part of it is
adopted it moves into `app.md` and this file loses that part.

**Decided 2026-10-23** (Camilo): Settings and Help leave their own windows and
become sheets over the main window, in the style of the Claude app's settings.
The sheet itself (the old §3) is built and lives in `app.md` §9.12 and §10; the
rest (§4 to §6) is a recommendation until he says otherwise.

## 1. What is wrong today

- **Two more windows to manage.** Settings and Help are windows of their own
  (1040 × 720, one of each), so they fall behind the main window, take a place
  in the Window menu, and Settings keeps a size of its own in
  `app-state.json`. Yet Settings acts on the session in front of the main
  window (the tray follows a saved default), and Help describes that window's
  keys: neither has a life of its own.
- **Settings has no search.** The palette finds a setting (`Section › Row`, over
  `sections::Section`), the window itself does not: with twelve sections, a
  setting you cannot place is a walk through the list.
- **A row reads as three columns.** A switch row is a bold name, its
  description in the middle and the switch with an `on`/`off` word at the
  right edge (`kit::switch`, the Capabilities page). The eye jumps across the
  page to pair a name with its switch, a long description is squeezed, and the
  word says what the switch already shows.

What works and stays: the sections and their four groups, every page's
content and words (all of it the SDK's: `agent::provider_form`,
`agent::provider_ops`, `agent::capability_rows`, `agent::mcp_config`,
`agent::settings_fields`), saving as a field is left, the key in the keyring,
Help's four sections and what each lists, the palette's Settings rows, the
eight commands and `⌘,`.

## 2. What the Claude app does

Settings is a sheet over the main window: the window behind is dimmed, the
sheet is inset from the window's edges with rounded corners and a close `×`
at its top right. On its left a search field over the section list, the
sections in groups (`Settings`, `This computer`) with an icon each; on the
right the section's page: a heading, then rows of a name over its description
on the left and the control (a switch) on the right, a rule between rows.

## 4. Search

A field at the top of the section list, `Search` in `hint` with the search
icon (the palette's filter at 13 px). In Settings it matches the palette's
`Section › Row` index (`agent::commands::fuzzy`, the palette's rules): the
section list gives way to the matching rows, grouped by section; `↑ ↓`,
`enter` or a click opens the section with that row in view and its control
focused, and the field clears. In Help it narrows Keys, Commands and What each
tool does together, grouped by section, so `⌘O` finds its binding and
`/settings` its command from the same field; About is not searched. `esc`
clears the field before it closes the sheet. The filters Keys and Commands
have today on the page go: the one field replaces them.

## 5. Rows

- **A switch or a choice** (Capabilities, Notifications, the headless switch,
  Logs): the name in `text` over its description in `muted`, both on the left
  and wrapping, the control on the right, vertically centred, a `line` rule
  between rows. The switch has no `on`/`off` word: its colour is the state,
  and its accessibility label names the row. A capability that cannot be
  turned off keeps `locked` in `hint` where the switch would be.
- **A text field** (a provider's form, an MCP server's, Web search, the
  editor): the label over the box, both the page's width less 24 px, the note
  under the box in its tone; a row of buttons stays as it is. The 140 px label
  column goes, so a long label or note no longer wraps in a narrow column.
- **Lists with a form** (Providers, MCP servers) keep their 300 px list and the
  form beside it; only the form's rows change.

`kit::field`, `kit::switch` and `kit::locked` are where this changes; the
pages call them (39 calls) and keep their arguments.

## 6. Icons on the sections

Recommended only if §5 "Icons" has a fitting 16 px icon for each of the
sixteen sections (twelve in Settings, four in Help) without new artwork;
otherwise none, and the groups' headings carry the list as they do today.

## 7. The work

1. ~~**The sheet**~~ (done): `Shell` hosts the Settings or Help sheet, the
   pages moved into it as they were, `⌘,` and the other openers find the main
   window, the windows' code and Settings' kept size are gone. `app.md` §9.12
   and §10 say so; the Settings and Help boards are drawn on the main window.
2. **Rows** (§5), with the Settings boards blessed again.
3. **Search** (§4), in both sheets.
4. **Icons** (§6), if they pass.

Each is one pull request on green `just verify`. 1 comes first; 2 and 3 touch
different files and can go side by side.

## 8. To confirm

- The sheet's margin and the width under which it fills the window (40 px,
  760 px) are guesses, to be judged on the boards.
- A press on the scrim closes the sheet. The Close ask keeps on a scrim
  press because it guards a loss; a settings sheet saves as it goes, so
  closing loses nothing.
