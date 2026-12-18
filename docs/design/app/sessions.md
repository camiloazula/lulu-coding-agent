# Sessions

Part of [the app design](../app.md).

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

- **One agent per open session** (`fleet.rs`). An `agent::Agent` runs one turn
  at a time (the ops that arrive during one wait), so two sessions run at once
  only if each has an agent. The window starts one when a session is opened
  (new, clicked in the sidebar, found by search, picked up), on the bridge's
  runtime, and they all stop when the app quits. A session is still the memory
  capability's: ids, transcripts and paths have the owner they always had and
  the app saves nothing. Each agent has a memory capability of its own over the
  one store: it holds the writer lock of the session its agent writes
  ([sessions.md](../sessions.md#one-agent-writes-a-session)) and lets go of the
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
  pane have nothing open), Close in a session's row menu (`…` or a right click),
  or File › Close closes a session; `⇧⌘W`, Close project in a
  project header's menu or File › Close project closes a project and every session open in
  it, and a row menu open on it (its header's or one of its sessions') closes
  with it. A turn running or a question waiting asks first, on a card centred in the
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
- **Each session is a `SessionView` entity** with its own agent, conversation,
  transcript list, pane (and its width), composer text, queue, popovers, facts
  and question, so switching loses nothing and a turn goes on behind. `Shell`
  (`views/shell.rs`) is the window's root: it draws the sidebar and the
  session in front, lists each project's saved sessions and branch, and
  watches every session. Its state is in parts, each in the file that holds
  what it does, with the handlers that call it: the open sessions
  (`OpenSessions`, `views/shell/open.rs`, which adopts and switches), the lists
  (`SessionLists`, `views/shell/lists.rs`, which folds, pins and reads the
  branches), the dock (`arranging.rs`), the sessions that were in front
  (`recent.rs`), git's reads (`git.rs`), the search (`search.rs`) and what is
  kept between launches (`keeping.rs`). The Settings sheet acts on the session
  in front; a saved config is handed to every other agent too
  (`AgentOp::RefreshConfig`, so it rebuilds when idle, never under a turn) and
  a session's tray follows it when it comes to the front.
- **The folder** the first session works in is the one the app was started in,
  unless that is `/` (what the Finder starts an app in): then the project it
  was last left on, else the home folder. The config an agent runs on is the
  user's file with the project config of its own folder over it, read from that
  folder (`agent::settings::project_config::read_folder`, which `Fleet::start` calls for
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
  [sandbox.md](../sandbox.md)) says why, with the fix, as it starts, for the launch
  folder (`boot`) and for each session `Fleet::start` opens. The launch's
  notices are the TUI's, in its order and through its sanitiser
  (`agent::present::start_notices::gather` on the launch folder; tui.md §9.9), the
  sandbox's after them, each drawn on one line. A config saved in Settings is
  handed to every agent with the renames, each for its own folder (the user's
  file with that folder's project config over it, never the first folder's) and
  session, and the tray of a session follows its agent's answer.
- **State beside a session's name** is the agent's: `running` (the light on its
  title, §7) while a turn runs; `⊘` and `waiting on you` while a question waits; `▲` and `stopped
  early` while the last turn ended in a problem (until the next turn); `✓` and
  `done` for a turn that ended while you were not looking (until you look: the
  session in front with the window in front); else when it was last used. The
  three that need you take the row's slot; any other state leaves it to the git
  icon of the session's folder (`GitReads`, below). A
  session not saved yet is as new as it was opened, so it is first in its
  project, named by its first message. A project lists its sessions by last
  activity (`directory::entries`): the newer of the save time (`SessionRow::at`)
  and the agent's last event (`Attention::active_at`, set when a turn starts
  or a question arrives, from `Clock::stamp`, which a held clock puts after
  every saved time, so a scripted window's ties keep the order the memory
  capability lists them in); `directory::needs_you` mirrors the rows that wait
  (`SessionActivity::needs_you`), `directory::listing` folds a project's list after
  `SHOWN`, six, and `WorkspaceGroup::show_all` is the open fold, kept in memory only. `WorkspaceGroup::archived`
  holds the project's archived sessions, read from `agent::sessions::listed`
  while the Archived view is shown. Reads of the lists are not ordered on the
  bridge, so each is stamped when it is issued and a change (an archive, a
  restore, a delete) makes every read issued before it out of date
  (`directory::Fence`: its result is dropped); a session being changed
  (`SessionLists::begin_change`, in `views/shell/lists.rs`, which holds the
  groups, the view and the folds) is left out of a list read meanwhile, so no row comes back
  for a frame; `directory::archived` is the
  Archived view's list by time (`directory::SidebarList` says which view the column
  shows, `directory::GroupBy` how the sessions are grouped, the part of it that
  is kept), `directory::by_time` the By time view's day groups
  (`directory::Day`, folded at six each, `SessionLists::toggle_day` opens one;
  it takes the clock's now and zone, which a held clock fixes at
  `clock::STILL_NOW`, so a board's days do not move)
  and `directory::archivable` the sessions Archive all done takes.
  `views/shell/recent.rs` keeps the order the open sessions were last in front,
  `⌃⇥`'s cycle and Back and Forward's walk (`FrontHistory`), and draws the
  chooser; `window_data/history.rs` is the pure history (entries, cursor,
  cap, forgetting) the walk is.
  `views/shell/archiving.rs` is Archive, Restore, Archive all done and the view:
  the SDK's `archive` and `archive_current` say every outcome, the app closes
  the open session first (the agent is stopped before the mark is set, as
  Delete does) and reads the lists again.
- **A session's row** (`views/shell/rows.rs`, `views/sidebar.rs`) is the
  same for an open session and a saved one. Its menu is the window's
  `RowMenus` (`views/shell/row_menu.rs`; the row it is for, where it opens,
  the item the keyboard is on in `views/shell/row_menu/items.rs`) drawn over
  the window
  (`views/shell/row_menu/layer.rs`); its keys are taken while
  it is up. Rename is a field in the row
  (`InputState`), saved with `agent::sessions::title::set` over the memory capability
  (the row says it at once, the lists are read again after) and left with `esc`
  or by leaving the field; the keyboard goes back to the row, each of which has
  a focus handle (kept by session id) and is a tab stop (`⇥` and `↓` from the
  search field enter them: its field's indent and move-down actions are taken
  first), so `F2` on it renames, `⌘⌫` asks to delete and `⌘.` opens its menu,
  which hangs from the row's `…` (the sidebar records each row's bounds while
  it draws; the selection, the edited title, the handles, their order, the
  bounds and the hovered row are the window's `Rows`). Delete asks on the Close ask's card (`Closing::Delete`), refuses with
  `present::session_in_use` while the session's turn runs or waits, stops an
  open session's agent first, and then calls `delete_session`; a close key
  never answers it. The pointer on a row is `Rows::is_hovered`, not a hover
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
  reader is `agent::turn::saved_turn`, and the app's `saved_turns` only adds the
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
  each run of such turns (`RowId::Saved`), not in each turn. Its Changes still
  come from the io record.
- **Notifications.** A question or a finished turn in a session that is not in
  front (or with the window behind) is announced: while the window is in front as
  a card at its top right; while it is behind as the
  system's notification (gpui's, with the same buttons; it asks macOS for the
  permission inside its first post and drops that post, so the app asks by
  itself beforehand: at launch, with `app.notifications` on, when the switch
  is turned on and from Settings' **Ask macOS**, never on a focus, §10). Outside an app bundle
  (`just bundle` makes one, `CONTRIBUTING.md`) the system declines to deliver, so
  a build run with `cargo run` shows nothing while the window is behind; when it comes back, the questions still waiting
  and the turns that finished unseen are cards again. A question asked while its
  session was in front is announced once the session is left or the window goes
  behind (nobody was told while it was in front). Allow once and Deny answer the question in that session's agent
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
  send moves it down (`views/session/session_frame.rs` builds the centre column, `views/empty.rs`
  the block, `WelcomeShown`; the Empty board compares the composer's place before and after
  the send); the chip is a keyboard of its own. The setup row's choices
  (`views/empty/setup.rs`) are asked of the shell once the session's update is over
  (it updates the sessions, this one among them): `Shell::move_empty` starts
  the session that replaces it (`begin_session` or `begin_tree_session`, what
  the new session takes along kept under the marker of the agent on its way: a
  start that fails, or whose project was closed meanwhile, takes nothing and
  leaves the empty session where it is), sets the text in it once it is in
  front and closes the one left behind if it is still empty and has saved
  nothing.
- **Kept between launches** (`window_data/window_state.rs`): the window's
  size, the review pane's width (its left edge is dragged, 320 to 760 px),
  whether it is open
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
  list by last activity, the newest six unless `WorkspaceGroup::show_all`); it has the
  row's menu, rename and delete (§13) and the panel toggles, names a
  worktree's branch, shows each folder's git state, floats over the window where it does not
  dock (`shell::docks_in`, read from the window's width each time it is
  drawn) and marks a search's words (§7).
  `views/shell/arranging.rs` holds where the sidebar is (`Dock`: docked,
  floating or hidden, and its width); a project moved (`Shell::move_workspace`)
  moves the open sessions' places with it (an agent on its way is named by its
  folder and how many times it was closed, never its place). A session's tick
  (`Ticker::tick`) is read by its own transcript and pane, and by `Shell::changed`
  for the light on a running title (`glint`): the shell keeps for each open
  session the head of the light (`OpenSession::glow`, `None` at rest and while no turn
  runs, a question waits, the clock is held or the title is empty) and draws
  the sidebar only when that changes, and only while the sidebar is drawn (not
  hidden or closed). A sweep over a nineteen-letter title is a draw for each
  of about twenty steps, then none for the forty ticks of rest, so a background
  session's tick draws nothing else outside its own window and nothing at all
  while it rests. `Ticker::light` is the tick the sidebar reads: none on a
  held clock, unless a scripted window holds one (`hold_light`, for the board).
  The session in front
  is drawn from a cache (`Entity::cached`), so that a notice to the shell draws
  the sidebar and not the transcript, the composer and the pane again; the
  shell tells the session when what it hands it changes (the welcome's setup, the width of what sits left of it:
  `SessionView::sidebar_width`, the docked sidebar's width, 0 where it is
  hidden or floats, which the composer's rows, the
  tray's compact widths and the pane's drag limit all subtract).
- **The git state of a row** (`views/shell/git.rs`, `agent::sessions::worktree::status`).
  A row shows the state of the folder its session works in: its worktree's, else
  its project's (`directory::entries` looks it up in `GitReads::states`, a map from
  folder to `WorktreeStatus`, and puts it on `DirectoryEntry::git`; Needs you's and By time's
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
  seconds (`agent::sessions::worktree::status` says an error for that, and `None` for a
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
  `show_all`) and the next launch lists; `window_data/directory.rs`,
  `window_data/sessions.rs` and `window_data/window_state.rs` test the pure
  parts (the activity order, the fold, the
  mirror and its count, the By time groups with the project named in each row and
  a fold of their own, the keys a file from an earlier build still holds and a
  `group_by` this build does not know). The Sidebar board is the design board; the same file walks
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
documentation.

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

## Sources of the sessions sidebar

The peers' sidebars that §7 and §13 were measured against: how each lists
sessions, archives them and gives one a worktree. Three choices answer what
users of those apps report: a session in a worktree is a session of its project
and is listed under it (§7), where Codex has lost worktree threads from its
project-grouped view; a row in the Pinned section names its project, where the
Claude app detaches a pinned session from it; and a session's history stays
with its project, where Zed's has been cut loose from its projects.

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
  own sections and views (Pinned, Routines,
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
