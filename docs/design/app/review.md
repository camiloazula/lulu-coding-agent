# Review

Part of [the app design](../app.md).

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
  with the diff in it each time the dialog opens, so there is none. It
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
a paste and the wheel, and nothing else of what a terminal application does.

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
  like the `!cmd` of the composer ([sandbox.md](../sandbox.md): the sandbox is
  for the model's commands, and what you type is yours): it has your
  environment and your files as a terminal window of your own would, and
  `TERM` is `xterm-256color` and `COLORTERM` `truecolor` in it. That is
  the same as with any terminal of yours, not more: a command the model runs
  can in principle open the shell's pty device and read or type into it, as it
  could any terminal of the person's, because the sandbox lets commands read
  everywhere and write under `/dev` (macOS) and `/dev/pts` (Linux), and
  Windows has no sandbox. So the line is that the app gives the model no
  way to it, not that the model's commands cannot reach it. (The sandbox does
  not deny the pty devices, `/dev/pts*` and `/dev/ttys*`.)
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
  any terminal that has OSC 52 on. The clipboard is never read by the
  program.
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
  bind, and the Meta of `⌥B` or `⌥F` is not sent: there is no setting that turns the
  composing off. A key with `⌘` held is never the shell's: it is the app's (`⌘K`,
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
  the terminal has no selection to copy.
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
