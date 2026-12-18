# Keys and layout

Part of [the app design](../app.md).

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
hands GPUI its chords, the menu bar and Help's Keys section read it,
and a command's key in the palette and in Help is
`keymap::command_key`; a test walks the table and finds every
binding in the menu bar or in Help. A view that handles a key itself reads
it through the keymap too (`keymap/typed.rs`): a reader for its place says
what a keystroke asks of it, and the view keeps its own checks of what is
held and what has the keyboard; no view matches a key by its name. Keys a widget handles itself (`enter`,
`y a n`, `@`) are rows with no chord. The commands with a key are `/mode`
(`⇧⇥`), `/settings` (`⌘,`), `/keys` (`?`) and `/exit` (`⌘Q`); `/model` opens the
tray's popover (`⌘,` is Settings, not this popover).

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
  than it less a 24 px margin and its list scrolls inside it. They are not
  centred on the project (the conversation and the pane beside it, under the
  strip), which would put them right of the window's middle by half the
  sidebar.
- **No header, a strip.** The sidebar runs to the window's top edge and holds
  the window controls, as Finder and the Claude app do. Over the centre column
  runs a **strip**, 34 px (the sidebar's title row: `TITLE_BAR_HEIGHT`), with a
  `line` rule along its bottom edge, so the two read as one bar across the
  window; the transcript, the empty session, the pane and the composer start
  under it, and nothing scrolls behind its buttons. Over the welcome
  (§9.16) it is on `sunk`, the sidebar's colour and the welcome's ground, so the
  window reads as one surface. It says where you
  are and acts on it: at the left the **session's title** with a chevron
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
  the folder is never out of sight. Apart from its buttons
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
  either. The native title bar's drag area may take their clicks on macOS.
  The buttons press what their keys press.
- **The running line.** Along the strip's bottom rule, over the centre column
  only, runs a line 2 px tall that says what the session in front is doing, for
  a reader who has scrolled up, or is far from the live node in Trace. It is
  drawn over the rule and the row of the strip above it (the last child of the
  column under the strip, so it is painted after the rule), so nothing moves
  when it comes or goes; it takes no press, and it spans the column from the
  sidebar's edge to the pane's (`SessionView::column_width`); where the pane is
  the column (expanded) it spans the pane, and the sidebar
  and a pane beside the column keep their plain rule. It shows under Chat and
  under Trace alike. What it shows is the terminal's progress bar
  ([tui.md](../tui.md) §4), state for state, from the same rule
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
  one a turn in order from the top (`views/rail.rs`, its layout in
  `rail/layout.rs` and its draw in `rail/rail_shown.rs`). It is the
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
  failed or ended unfinished `err` (the SDK's `TurnStanding`, from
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
  `RailMetrics::reach`, and 4 px before and 8 px after it), inside the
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
  **project** ([projects.md](../projects.md)): its name is the project's, from
  the user's `projects:` (`agent::commands::project::Project::find` on its folder), and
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
  **One list per project, by last activity**: a session is a row and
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
  - **Every project collapses**. (The word is the project's: the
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
  - **Pinned** is a section under Needs you and above the project
    groups, in By time too, that lists the pinned sessions of every
    project. The pin is the memory capability's (`SessionMeta::pinned`,
    `sessions.md`), so a pin is the same in every frontend, and a session
    pinned from the app is first in the TUI's `/resume` and in an editor's
    `session/list`. **A pinned session moves there**: its row leaves its
    project's list (and in By time its day group), and the row in Pinned is
    its own, not a mirror. Pinning is a lasting choice of where a session
    lives, and a pin is meant to hold a session still, which a second row
    moving by activity in its project would undo (Needs you,
    unlike it, is a mirror because what waits on you passes). The row still names its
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
    row; each row is a stop of the keyboard; `↑` `↓` and `⇥` `⇧⇥` move along the
    rows (past the last, to the composer; before the first, to the search
    field), and in a rename `⇥` and `⇧⇥`, and in the search field `⇧⇥`, keep
    the keyboard where it is; `⏎` or space opens the row's session, `F2`
    renames, `⌘⌫` asks to delete, `⌘.` (also the
    context-menu key and `⇧F10`) opens its menu (on a project's header `⏎`,
    space, `←` and `→` collapse and open it, above), `⇧↓` `⇧↑` and `⌘A` select
    (below), `esc` goes back to the composer; with the menu up, `esc` closes it
    first, and with rows selected it clears them first. Help names each.
  - **Rename** edits the title in the row: it becomes a field with an `accent`
    border, `⏎` saves it through `/title`'s own code (`agent::sessions::title::set`),
    `esc` leaves it, and the keyboard goes back to the row. **Delete…** asks
    once on the Close ask's card, centred in the window on a scrim, with the TUI's words,
    `Delete session <id>?` over the title, Delete and Keep, and only its button
    deletes (`⏎`, `esc` and the close keys keep); it is refused with a notice while
    a turn of the session runs or waits (`sessions.md`), and an open session is
    stopped before it is deleted. The refusal, the deletion and every outcome
    line are `agent::sessions::delete`'s, which the TUI calls too. Rename saves
    nothing for a field left as it began, takes the name back for an emptied one
    (`/title --clear`), and works on an open session the list has not read yet.
  - **Archive** puts a session away: out of every list, kept, found by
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
  - **Select** several sessions and act on them together. `⌘`-click on a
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
  - **A session in a worktree**. Every session of a project shares its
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
    repository's root. The session is **listed under its
    project**, never as a project of its own (`agent::sessions::same_directory`
    folds a `cwd` under `<workspace>/.lulu/worktrees/`; `⌘O` stays a folder you
    chose), with the git icon of its own folder in its slot and its branch in
    its tooltip (above); the strip's
    branch is the session's (`Shell::front_branch`) and the project header's
    stays the folder's. The branch of an open session and of each saved row is
    read from its worktree off the window's thread every few seconds and after
    a title. **Titling renames the branch**: `agent::sessions::title::set` (Rename,
    `/title`) renames `lulu/<name>` to `lulu/<title-slug>` (letters, digits and
    `-`, 40 at most) while the branch is one lulu made, has no commit of its own
    and is not pushed, with no model call and no word said when it may not.
  - **Leaving a worktree** is `agent::worktree`'s one rule, which the app and
    the terminal's and the editor server's `/resume` delete follow. **The
    worktree is the unit, not the session**: another session in it, saved and
    not archived
    (`used_elsewhere`, asked of the memory capability, not of the sidebar's
    fifty rows) or open in the window (`OpenSessions::trees`, saved or not: after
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
  - **By time** lists the same rows under the day groups of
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
  - **`⌃⇥` and `⌃⇧⇥` cycle the recent sessions**. The window keeps the
    open sessions in the order they were last in front, the one in front first
    (`FrontHistory`, by the key of each open session, so a close or a move of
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
    crosses the docking width either way (`Dock::set_width`). Choosing a
    view (Archived, By time) or `⇧⌘F` where it floats opens it on that view
    (`Dock::show`). `⌘1…9` counts the rows as drawn, as everywhere. A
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
  attachments, its text and its tray, the composer at the bottom of the column
  in every state but the empty session, whose welcome (§9.16) has it in the
  middle of the column under a setup row, in a block 760 px wide. The
  transcript, the live area and the composer share one measure: 760 px at most
  (`views::column::MEASURE`, the welcome's block, so the composer keeps its
  width when the first message is sent), centred in the column. In a column
  narrower than 760 px and its two margins nothing is capped: the composer's
  side margin (16 px, `COLUMN_MARGIN`) in from the column's left edge, as
  before. The same holds under the Trace view (§16): the plane takes the whole
  column, but the composer under it is capped at 760 px and centred in the
  column, as under the transcript, so the box does not change width when the
  view is switched. The message's bubble, the work row, the answer, the steps,
  the live area and the composer's box start on the same line
  (`views::column::column_side`), at every window width. The live area and the
  composer's box end on the same line too; the transcript's rows end at the
  same place, or earlier, at the turn rail's gutter (66 px from the column's
  right edge at the default text size, more with the text:
  `rail::RailMetrics::gutter`) where the centred column leaves less room than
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
  alone says (`agent::settings::model_ops::provider_problem`: no protocol, or the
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
  TUI's status row as well, `enter queues
  while the turn runs`, and `the queue is full: 100 messages wait` once 100
  wait) take the tray's left side for the moment they apply.
- **Review pane** (480 px, or as dragged, `sunk`, `⇧⌘O`, or a click on any row): four
  tabs, Steps, Changes, Files and Terminal (§14), the counts beside the first three (the strip's
  Hide Side Panel closes it); the tabs share the row, and where they are wider than the pane
  they give up one thing at a time (`TabStripFit::of`, from the labels measured in the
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
(`SessionView::pane_beside`), as wide as it was dragged, less what the transcript
needs for its 360 px, never under 320; only Expand Side Panel puts it in the
session's place. The tray and the composer measure the centre column, the
window less the docked sidebar and a pane beside it
(`SessionView::column_width`): the tray drops the profile when the column is
under 760 px and shortens the model to its short name under
620 px (`agent::present::short_model_name`: the last path component of its
id, cut at its first `-` or `:`, as the TUI's status row does), so a pane
beside the session can do it in a wide window. At any width the model and
the provider are cut with an ellipsis at their widest, and give way while
the other facts keep their widths (the tray, above).

## 8. Formats and wording

tui.md §8, unchanged: the same formatters, from `agent::present` and the
SDK. A turn's work and its answer are told apart by the SDK too
(`agent::turn::TurnView::work_blocks`: everything between your message and the
answer, a thought after the last step included; the answer is what follows
it), and the window draws no summary of a
turn in the list. The answer's first sentence, or the problem's title when it
ended in one (`TurnView::summary`), is the body of the notification a session
out of sight posts when its turn finishes (§6); a session's title is what the
TUI saves.
