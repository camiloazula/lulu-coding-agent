# Sessions, history and compaction

Who owns a session, how a turn is recorded, and how a long conversation is
compacted.

## A session has one owner: the memory capability

Session ids, transcripts, and every session path come from the memory
capability's `capabilities_core::SessionMemory` resource and its
`SessionLayout`. Never build a `.lulu/sessions` path by hand. A session is
kept in two places:

- **The home store** (`~/.lulu/sessions`) holds the session's log,
  `<id>.jsonl`, its writer lock `<id>.lock` and its trace record `<id>.trace`,
  each owner-only ([how a session is stored](#how-a-session-is-stored)), and
  the index of every log, `index.sqlite` ([the index](#the-index)). What a
  window draws as fact is here.
- **The workspace folder** (`<workspace>/.lulu/sessions/<id>/`, the
  `SessionLayout`) holds the session's spills, artifacts, the events journal,
  the changes record and images. The session's own tools can write there, so
  a window never draws what a turn did from it.

A picture a tool returns is a file in `SessionLayout::images`: an MCP server's
`image` block is written there as `<tool>-<n>.<ext>` and the tool's result
names the path, which the model gives to `describe_image`
(`capability-mcp`, `max_image_bytes`). The block in the result carries the
same `path` and `bytes` a screenshot tool returns, and no more: the
screenshot has no display-only fields, and no frontend draws a picture from a
tool result, so both show as an ordinary tool row. There is no picture card for
a tool's image.

- The session layer goes through the bundle: `reserve_session_id`,
  `open_session`, `clear_session`, and the turn methods.
- Frontends list, load for replay, and delete through the resource.
- Deleting a session removes its log, the files beside it (its writer lock,
  its append lock and its trace record) and the workspace directory it last
  saved from, and lets go of its writer lock; a session another lulu process
  holds is not deleted
  (`MemoryError::Busy`, [one agent writes a session](#one-agent-writes-a-session)).
  Others fall to memory's 7-day orphan sweep; logs fall to
  `logger.retention_days`.
- A frontend never deletes the session it is talking to while a turn runs (the
  turn's save would bring it back). Deleting it when idle moves the frontend to
  a fresh session id. The app's sidebar refuses the same way: Delete… on a
  session whose turn runs or waits says so (`present::session_in_use`), and on
  any other asks once (Delete / Keep, `present::delete_session`) and stops the
  session's agent before the memory capability deletes it, so its last save
  cannot bring it back.
- A frontend owns which session it is talking to and names it on every op.
  Neither the session layer nor the bundle keeps a "current" session.
- The session layer's headless `/clear` deletes the named session (a frontend
  like ACP keeps its id across a clear). The TUI's `/clear` instead starts a new
  id and keeps the old session.

## How a session is stored

A session is one append-only log, `<id>.jsonl` in the home store: a JSON
object a line, never changed in place.

- **The records.** The first line is `session` (the log's `version`, the id,
  when it was made, its `cwd` and `model`). After it, in the order they
  happened, each with the time `at`:
  - `messages`: messages appended to the conversation, starting at index
    `from` (what the log holds past `from` is replaced), with the `model` and
    `cwd` of that save.
  - `history`: the whole conversation, replacing what came before.
  - `title` (the name, or `null` to take it back), `archived` (`true` or
    `false`) and `pinned` (the pin's place, or `null` to take it off). These
    replace the sidecar files `<id>.title`, `<id>.archived` and `<id>.pinned`.
- **Reading it** replays the lines in order. A line that does not parse is
  skipped with a warning (a crash mid-append leaves at most the last line
  torn), and a writer that finds the log not ending in a newline starts its
  line on a new one, so a torn line never swallows the next. A `messages`
  record whose `from` is past the messages the log holds is unreadable and
  skipped too, never spliced in. A log with no `session` record that reads (a
  first line torn) gets one at its next save.
- **What a save costs** is what changed, not the conversation. The backend
  keeps, for the session it holds, a digest of each message the log holds; a
  save appends `messages` from the first message that differs (a turn appends
  its pair, a `/retry` or an edit only the changed tail), and writes `history`
  only when not even the first message matches (a compaction). With nothing
  cached (the first save after the lock was taken), it reads the log once,
  before it takes the append lock; under the lock it reads again only if the
  log grew in between. Naming and archiving read nothing; pinning reads the
  log, to keep a pin's place.
  The backend runs one save of a session at a time, so what it keeps never
  goes stale under a second.
- **A log is rewritten compactly** when it has grown past twice the size of a
  fresh compact log (its `session` record, its latest `title`, `archived` and
  `pinned`, and one `history`) and past 256 KiB. The writer holds the append
  lock from its read of the log through the rename: the compact log is written
  to a temporary file, flushed to disk, renamed over the log and the directory
  flushed (a file system that cannot flush a directory is let be: the rename
  is done), so a crash leaves the old log or the new one, whole. Only on unix:
  elsewhere a log is not compacted.
- **The list's order is the last `messages` or `history` record's time**, not
  the file's modified time: naming, archiving and pinning append a line but
  move nothing in the list. Listing, the pinned list, a session's meta and the
  prune read [the index](#the-index), never every log.
- **A pin's place is the time it was pinned** (milliseconds since the epoch;
  one process places each pin after its last, so pins made one after another
  keep their order), so pinning needs no read of the other sessions and two
  windows pinning at once cannot collide; a tie sorts by id. Archiving appends
  `pinned: null` after `archived: true`, so a crash between them leaves a
  session archived and unpinned; the reader takes the pin off at the
  `archived: true` record itself, so a restore after such a crash does not
  bring the old pin back.
- **Every append takes the log's append lock**, an exclusive OS lock on the
  sidecar `<id>.jsonl.lock` (as a trace record's writes take
  `<id>.trace.lock`), for the length of one write, so a sidebar naming a
  session that another window is writing never interleaves with it. The log
  itself is never locked, so no platform's mandatory locks block a reader, and
  an append opens the log by its path only once it holds the sidecar, so it
  always writes the current file (a compacting rewrite's included). Naming,
  archiving or pinning a session whose log was removed says it is not found;
  an append lock still held after two seconds is `MemoryError::Busy`. Taking
  the sidecar checks that the file locked is still the one at its path, as
  the writer lock does. The sidecar is unlinked only by one holding it, and
  only while the log is still absent: with its session, by an append that
  found the log removed, and by the prune for one with no log.
- **Sessions saved as `<id>.json` are not read.** Nothing imports them: their
  files are left where they are and can be deleted by hand.

### The index

`index.sqlite`, beside the logs in the home store, holds what a list row says
about each log, so that listing, the pinned list, a session's meta and the
prune need not replay every log. It is an index and never the truth: every row
is rebuilt from its log, and lulu works the same without it (the `sessions`
crate's `store/index.rs`; Codex keeps its SQLite index of its rollouts the same
way). SQLite is compiled into lulu (`rusqlite`, `bundled`).

- **What a row holds.** One row a log, keyed by the id it is stored under: the
  id its `session` record names (a log with none has a row and is never
  listed), its `cwd`, `model` and when it was made, when it was last saved (as
  written, and in nanoseconds for ordering, empty when the time does not
  read), one character a message (`u` a user message, `-` any other, so a
  `messages` record from `from` drops what it replaces and the turn count and
  first-line title still come out right), the first user message's title and
  the name given, the archive mark and the pin as the records leave them.
  With it, which bytes of which file the row covers: the log's length,
  modified time, device and inode, when the log was read for the row, the
  offset after the last whole line read (`indexed_to`), the at most 64 bytes
  before that offset (the tail fence) and the log's first 64 bytes, its
  `session` record's id and time (the head fence). `PRAGMA user_version` is
  the schema's version, 1. There is no full-text search.
- **One fold.** A row is the log folded line by line by the same code a
  replay runs (`log::Fold`, `store/summary.rs`), stopped at the last whole
  line and taken up from the row's state when the log grows; a last line with
  no newline is read only once it reads as a whole record (a writer never
  adds to a line, so one that reads is whole; one that does not may be an
  append still being written). So the index and a replay never disagree, and
  a test holds them to it over every shape of log, against the store's own
  replay and a plain replay of every message.
- **Kept up with the logs.** Before a list, the pinned list or the prune
  answers, one `read_dir` and a stat of each log are compared with the rows.
  A log the same as its row (length, inode and modified time) is skipped,
  unless its modified time is within two seconds of when its row read it (a
  file system's clock may be that coarse, so a change of the same length
  would not show: git's racy rule). One that grew, or such a fresh one at
  the same length, still the same file, whose head and tail fences still
  hold is read only from `indexed_to` (for a fresh one, often nothing), so a
  save followed by lists never replays the log. Its row is written again
  with the new read time, unless the read found nothing new and that time
  would leave the row as fresh: then the row keeps its old read time and the
  next sync reads its tail again, so lists after a save, once its row is
  written, write nothing until the two seconds pass, and then once. One that
  shrank, changed without growing since a row that could be trusted (an
  append always grows a log, so it was written over), is another file (a
  compacting rewrite) or whose fences no longer hold (a log written over, or
  made again under its id) is replayed whole. A row with no log is dropped
  and a log with no row replayed whole. A session's meta brings its one log
  up to date the same way; a delete drops the row. Logs are read outside any
  transaction, and what changed is written in one (`BEGIN IMMEDIATE`,
  waiting up to two seconds for another process's write); a sync with
  nothing to write begins none.
- **A save never waits on it.** After its append, a save, a name, an archive
  mark or a pin brings its one row up to date only if the index is open and
  free: when it is not open yet (a save never opens it: opening, checking and
  preparing it are a list's, the pinned list's, a meta's or the prune's
  work), another use in the process holds it (a list rebuilding it) or
  another process is writing it, the row is left, and the next sync finds
  the log grown.
- **When it fails, the logs answer.** It is opened at the first list, never
  through a link, the file made owner-only first (an existing one, with its
  `-wal`, `-shm` and `-journal`, loses any group or other permission), in WAL
  mode with `synchronous = NORMAL`, or with the rollback journal where WAL
  cannot be held (a network home). An index of an older version, or of this
  version whose table, columns or indexes are not the ones this build makes,
  is dropped and made again in one transaction; one of a newer version is
  left untouched. A file that is not a sound database (`quick_check`, or
  SQLite saying it is corrupt) is renamed `index.sqlite.corrupt-<time>`
  (with its `-wal`, `-shm` and `-journal`), only while the file at the path
  is still the one found damaged (another process may have replaced it
  already); older sets put aside are deleted, keeping the one just made and
  the newest there, and a new index is built. An index file moved or removed
  while it is open (SQLite's `READONLY_DBMOVED`, or a stat of the path) is
  closed and a new one opened. An index of a newer version, or one that can
  never be written here (a read-only file or file system, no permission), is
  off for the rest of the process: every call replays the logs, and none
  tries it again. One that cannot be opened (a directory in its place, no
  file handle left) is left alone for a minute, then tried again. Any other
  failure makes that call replay the logs, and the index is opened again at
  the next use. Replaying without the index reads every log: a modified time
  says nothing sure about a log's last save. The index only warns (once,
  until it works again): a save never fails because of it.
- **The prune ranks by the last save**, as the list does, past the 500
  newest (`LIMIT -1 OFFSET 500`), not by modified time; it counts the logs
  first, so under the cap it neither stats them nor touches the index. Once a
  session's lock is probed, its pin is read again from its one log, and the
  workspace folder reported with it is the row's `cwd`. The index's files are
  never pruned.

### One agent writes a session

A session's turns are written by one agent at a time, across every lulu
process (the terminal, an editor's ACP server and the app all share the home
store). The memory backend holds the session's writer lock, an exclusive OS
lock on `<id>.lock` (`File::try_lock`), which the OS lets go when the process
ends, so a crash leaves nothing stale.

- **An agent holds at most one session's writer lock**: the one it last
  reserved, opened or ran a turn in. Taking a lock lets go of every other the
  agent holds (a take refused as busy lets go of nothing). A take waits up to
  250 ms for another holder first, so a prune's brief look at a session is
  never taken for the session being open elsewhere. So an agent that
  serves several sessions in turn (ACP's one agent for an editor's threads)
  moves the lock with the thread it is working in: a new thread's reserved id,
  or a turn in another thread, lets go of the thread before, and an archived
  thread is let go once the next id is taken.
- **Taken** when the agent reserves an id (the lock is the claim: a creator
  that cannot take it mints another id), opens a session (`LoadSession`, after
  checking the session reads and before taking it out of the archive, so a
  session open elsewhere is refused with the agent's lock and the session's
  archive mark as they were), or
  runs or saves a turn (taken as the turn starts, so a turn of a session open
  elsewhere fails before it runs).
- **Let go** when the agent takes another, on `NewSession` (every lock), when
  the session is deleted, and when the agent shuts down. `ResetSession` takes
  no lock and lets go of none (the TUI sends one for the session it left), and
  a session boundary in the capabilities lets go of nothing.
- **Held by another process**: opening the session fails, and so do saving,
  clearing and deleting it, with `MemoryError::Busy` ("session <id> is in use
  by another lulu agent"), which every frontend says in
  `present::session_open_elsewhere`'s words ("This session is open in another
  lulu window or editor."). A delete or a clear waits up to two seconds for
  the lock first, so a save an agent is finishing as it stops (the app closes
  a session's agent, then deletes it) settles before it; a delete that finds
  the log gone once it has the lock (another delete won) removes nothing,
  fails nothing and leaves no lock file. Naming, archiving and
  pinning are not turns: any process may do them, under the log's own lock.
- **After the lock is taken** the backend drops what it cached about the log,
  since another process may have written it in between.
- A lock file is left in place when its holder lets go (removing a lock file
  someone may be opening is a race); it is removed with its session, and the
  prune removes one with no log beside it that nobody holds (and makes none:
  it probes a session's lock without creating its file). Taking the lock
  checks that the file locked is still the one at the path, so a lock removed
  under a waiting process is never trusted.

## A session has a title

`SessionMeta::title` is what a session list calls the session. It is the first
line of the first user message, trimmed, as it always was (the context lulu
appends to a prompt is cut off; at most `TITLE_MAX_CHARS`, 80, with a `…`),
until the session is named: `SessionMemory::set_title(id, words)` stores
`tidy_title(words)` (whitespace folded to single spaces, cut at 80) with the
session, and the list says that from then on. Words with nothing in them take
the name back, so the session is called its first message again: `/title
--clear` says so in every frontend, and the app's Rename does it when its field
is emptied (a field left as it began saves nothing, so the first-message default
is never frozen into a name). Naming a session needs a saved one (`MemoryError::NotFound` for an id with no
transcript, which a frontend says as "send a message first").

- **Where it is kept.** The file backend appends a `title` record to the
  session's log ([how a session is stored](#how-a-session-is-stored)); the
  last one says the name, `null` when it was taken back. A save of the
  conversation (every turn, and a compaction) writes `messages` or `history`
  records and never a `title`, so the name survives them and a reload of the
  store; naming writes no conversation, so it does not move the session in the
  list (which ranks by the last save). It needs no writer lock: any lulu
  process may name a session. Deleting or pruning the session removes its log,
  name and all.
- **Who sets it.** `/title <words>` in every frontend (`agent::sessions::title::set`:
  the TUI, ACP and the app's composer say its outcome in the same words), and
  the app's sidebar, whose Rename edits the title in the row and saves it
  through the same function. The TUI's `/resume` list, ACP's `/resume list`
  and the app's sidebar and palette show the title.

## A saved session runs where it was saved

A session's `cwd` (`SessionMeta::cwd`, the last one its records name) is the
folder its agent worked in, and opening the session again runs it there: its
tools, shell, project and project config, guide files and sandbox are that
folder's, whatever folder the frontend was started in. Its history, its spills
and its changes record are about that folder, and its folder finds its project
([projects.md](projects.md)). `agent::session_folder` decides it once, with
its words:

- **A frontend that starts on a session** (`lulu --session <id>`, the TUI and
  one-shot): `sessions::session_folder::start` gives the folder, and the terminal moves
  into it before anything reads the working directory, as `--worktree` moves
  into its worktree. Started anywhere else, it says so once at start
  (`Session <id> runs in <folder>, the folder it was saved in.`; on stderr in
  one-shot). A session saved in a worktree runs in the worktree.
- **A folder that is gone** (moved, deleted, a worktree removed, a disk not
  mounted) is refused, never replaced by another: `Session <id> was saved in
  <folder>, which is not there any more; a saved session runs only in the folder
  it was saved in.` The terminal prints it as `lulu: …` and exits with status
  2, before any model call.
- **A session that recorded no folder** (an empty `cwd`, or a relative one: a
  log whose records name none) runs where the frontend was started, and says so:
  `Session <id> has no saved folder; it runs here, in <folder>.` Its next save
  records that folder.
- **An agent that already works in a folder** cannot move: the TUI's `/resume`
  (the sheet, the palette and `/resume <id>`) loads a session saved in the
  folder it works in, and refuses one saved anywhere else, a worktree of it
  included, naming where it runs (`sessions::session_folder::load_here`: `Session <id> was
  saved in <folder> and runs there, not in <here>. Open it with lulu --session
  <id>.`); one that recorded no folder loads, with the notice above.
- **The desktop app** starts a saved session's agent in its folder (a worktree's
  under its workspace, `app.md` §7), so it never meets another.
- **ACP** is the editor's: `session/load` carries the folder the editor names,
  as the protocol has it, and the server's tools work in the folder it was
  started in ([acp.md](acp.md)); the saved folder only makes a replayed diff's
  paths absolute. Neither `session/load` nor its `/resume load` moves or
  refuses a session saved elsewhere.

`lulu --session` cannot be combined with `--worktree`: a saved session runs in
the folder it was saved in, not in a new worktree.

## A session may run in a worktree

A session's `cwd` (`SessionMeta::cwd`) is the folder its agent worked in. For a
session in a worktree of its own (`agent::worktree`: the terminal's `lulu
--worktree`, the app's New session in a worktree) that is
`<workspace>/.lulu/worktrees/<name>`, on a branch `lulu/<name>`. The memory
capability stores it like any other `cwd` and knows nothing more; a frontend that
lists sessions by workspace reads a `cwd` with `.lulu/worktrees/<name>` in it as
its workspace's (`agent::sessions::worktree::of_cwd` and `belongs_to`; the app's
sidebar folds it, `app.md` §7), whether or not the folder is still there. Titling
the session renames its branch (`agent::sessions::title::set`). The memory capability
deletes no worktree; what leaving one comes to (another session in it keeps it,
a clean one goes unasked, one with files not committed asks, a session closed
with nothing saved takes its clean worktree and branch with it) is
`agent::worktree`'s one rule, which the app's sidebar, the terminal's `/resume`
delete and the editor server's `/resume delete` follow (`app.md` §7,
`acp.md`).

When the main checkout can be named, the workspace block of a session in a
linked worktree says so on a `Git worktree of` line, and a session whose folder
holds worktrees (lulu's `.lulu/worktrees/<name>` and any other tool's)
names them on an `Other checkouts inside it` line; what the walker does with
a worktree below its root is in [architecture](architecture.md), and what a
`bash` line that went through them is told in
[weak-model guards](weak-model-guards.md#other-checkouts-of-the-repository-are-left-out).

## A session can be archived

`SessionMeta::archived` says a session was put away: out of every list, and
kept. `SessionMemory::set_archived(id, bool)` sets it (`MemoryError::NotFound`
for an id with no transcript, which a frontend says as "send a message first"),
and the memory capability owns it as it owns the title: one owner, nothing
added by a frontend.

- **Where it is kept.** The file backend appends an `archived` record to the
  session's log (`true`, or `false` to restore), as it does the name: a save of
  the conversation never writes one, so the mark survives every turn and a
  reload of the store, and archiving writes no conversation, so it does not
  move the session in the list. It needs no writer lock. Deleting or pruning
  the session removes its log, mark and all.
- **The listing reports it and does not filter.** `list_sessions` returns
  archived sessions too, each with `archived` set, so one listing serves a
  frontend's list and its Archived view; search reads the same list. A frontend
  leaves archived sessions out of the list it shows through
  `agent::sessions::listed(memory, limit, archived)`, the one place that
  filters.
- **The words.** `agent::sessions::archive(memory, id, in_use)` and
  `agent::sessions::restore(memory, id, in_use)` say the outcome in one set
  of words for every frontend, as `delete` does:
  `Archived <title>`, `Restored <title>` (the id for a session with no title),
  `Session not found: <id>`, and, while a turn of the session runs or waits (or
  a load of it is pending), `present::session_in_use`: a session in use is not
  put away under the person using it (Delete's reason, that the turn's save
  would bring it back, is not this one). `archive_current` is `/archive`'s form
  (`present::ARCHIVE_NOTHING_SAVED`, "send a message first", for a session not
  saved yet). `restore_if_archived` is what opening an archived session does,
  and the agent does it where every frontend opens one: `AgentOp::LoadSession`
  takes the session out of the archive and its reply carries the words
  (`Restored <title>`; a restore that fails fails the load). So `/resume`,
  `lulu --session <id>`, ACP's `session/load` (an editor reopening the thread
  of a conversation archived under its id) and the app's sidebar all restore, and
  none can leave an archived session taking turns.
- **Who sets it.** `/archive` in the terminal and in an editor. The TUI
  archives the session it is in and starts a new id, as its `/clear` does (the
  archived conversation is kept). ACP continues the editor's thread in a new
  conversation, the thread keeping its id as it does after `/clear`; unlike
  `/clear` it does not keep the conversation's id, since the next turn would
  save over the archived conversation. `/resume` (TUI), `/resume list` (ACP) and
  the TUI's palette leave archived sessions out; `/resume --archived` lists
  them alone, each marked `archived`.

## A session can be pinned

`SessionMeta::pinned` says a session was pinned, and where it is in the pinned
order: a pin made earlier is lower, and a pin keeps its place until it is taken
off. `SessionMemory::set_pinned(id, bool)` pins it or takes the pin off
(`MemoryError::NotFound` for an id with no transcript), and
`SessionMemory::pinned_sessions()` lists the pinned sessions of every workspace
in pin order, however long ago each was saved. The memory capability owns it as
it owns the title and the archive mark. In the
app's sidebar a pinned session moves to a Pinned section that names its
workspace (`app.md` §7).

- **Where it is kept.** The file backend appends a `pinned` record to the
  session's log holding the pin's place: the time it was pinned, in
  milliseconds since the epoch (one process places each pin after its last,
  so pins made one after another keep their order), so pinning reads no other
  session; pins of one instant from two processes sort by id. Pinning a pinned session appends nothing, so the pin
  keeps its place; unpinning appends `pinned: null`. A save of the
  conversation never writes one, so the pin survives every turn and a reload of
  the store, and pinning writes no conversation, so it does not move the
  session in the list. It needs no writer lock. Deleting or pruning the
  session removes its log, pin and all; the prune of the oldest sessions past
  the store's cap keeps a pinned one.
- **A pinned session is never archived.** Archiving takes the pin off, and
  restoring does not put it back; pinning an archived session takes it out of
  the archive. The listing reports `pinned: None` for an archived session.
- **The words.** `agent::sessions::pin(memory, id, pinned)` says the outcome
  in one set of words for every frontend: `Pinned <title>`, `Unpinned <title>`
  (the id for a session with no title), `Session not found: <id>`, or
  `Pin failed: <why>`. A session in use is pinned as any other: a pin disturbs
  no turn. `pin_current` is the form for the session a frontend is in
  (`present::PIN_NOTHING_SAVED`, "send a message first", before anything is
  saved).
- **Who sets it, who shows it.** The app's sidebar (a row's menu and the
  strip's) and its palette pin and unpin; a pinned session moves to the
  sidebar's Pinned section (`app.md` §7). `agent::sessions::pinned_first(memory, limit)` lists
  the pinned first, in pin order, then the newest of the others: the TUI's
  `/resume` sheet marks them `pinned`, and ACP's `session/list` and `/resume
  list` keep them first. `pinned_first_in(memory, workspace, limit)` is the
  same list for one workspace (its own pins, then its newest others, its
  worktrees' sessions with them): what `session/list` sends an editor that
  names its folder. The terminal and an editor have no pin command.

## The agent is a pure appender of turn history

- Only mutate the current turn's tail; never mutate the caller-supplied prefix.
- The system prompt is injected per request and never stored in history.
- Every message the run appends is stamped with its `run_id` and, inside a
  session, its `conversation_id`. The run result returns them as
  `new_messages`.
- The bundle's conversation layer records durable cross-turn history as
  user/final-assistant pairs taken from `new_messages` (ids kept, tool calls
  and results dropped; what a turn did is kept
  [beside it](#what-a-turn-did-is-kept-beside-the-transcript)) and saves them
  through the memory resource.
- Between turns the conversation lives only in memory's store. Never cache it
  in the session layer or in a frontend, and no session-layer function reads or
  writes it.

## What a turn did is kept beside the transcript

The transcript holds each turn as your message and its final answer, and
nothing else. Beside it the memory capability keeps a record of what each turn
did, so a saved session shows its turns' steps and not only the words.

The record is kept for the Trace view ([app.md](app.md) §16), which makes
yesterday's session the one most worth looking at; its cost is paid as below.

**Where it is.** `<id>.trace` in the home store, beside the session's log
`<id>.jsonl`, with the same owner-only mode. Never in the workspace: a window draws
it as fact, so the session's own tools must not be able to write it. Its path
comes from the memory capability's file backend (`trace_file_path_in`, in the
`sessions` crate) like every session path, and the resource writes and reads
it: `SessionMemory::append_trace(id, lines)` and
`SessionMemory::load_trace(id)`, which gives a `TraceFile`. Their defaults
keep nothing and read nothing, so a backend that keeps no record shows every
turn it saved as the words.

**What a line is.** One JSON line per entry, in an envelope memory owns
(`capabilities_core::TraceLine`, `TRACE_VERSION` 1; its schema is pinned with
memory's in `capabilities/memory/tests/golden/memory.json`):

- `{"v":1,"kind":"version","key":…,"body":…}`: a text or a tool a request was
  sent, written once in the record, by its version (32 hex digits of a
  SHA-256). A piece over 64 KiB is `null`: not kept.
- `{"v":1,"kind":"turn","run":…,"refs":[…],"body":…}`: one turn, by the
  `run_id` its messages carry, with the versions it refers to.
- `{"v":1,"kind":"after","run":…,"body":…}`: a change to the session or a
  compaction that came after the turn and before the next, written as it
  happens. What changed before a resumed launch's first turn is written
  as such a line of the record's last turn when that first turn ends, its
  node ids marked as another launch's (`foreign`), so it takes new ones
  when read back.

Memory never reads a body. A turn's body is the agent's
(`agent::turn::trace::RECORD_SCHEMA` 1, pinned by a checked-in record,
`sdk/agent/tests/golden/trace-record.jsonl`: one test fails when a line
this build writes differs from it, another when it no longer reads back as
the turns it was written from, so a renamed type cannot turn every saved
record into an unrecorded one unseen; changing it needs a `RECORD_SCHEMA`
bump and a migration or an honest fallback. An added optional field does not
change the schema (it reads as absent from an older record, and a second
checked-in record, `trace-record-before-broken-stream.jsonl`, pins that); a
rename, a removal or a new meaning does): the wall time the turn began (milliseconds since the epoch), how long
it took, whether it opened with your message, the turns it refers to, its
blocks (bounded) and the trace's log, with times in milliseconds from the
turn's start, and the lines each edit added and removed. The log holds the
requests (usage and whether the server reported it, ending, stop reason,
first token, what a stream that broke during a call held, what the repeat
watches saw of its stream, the versions each was sent), the calls (labels,
statuses, sizes, rewrites), the waits on you and the answers, the first lines
and times of thoughts and drafts, hooks, context asides, nudges with their
text, changes to the settings, and what could not be placed.

**What it keeps, and by reference.**

- Your message and the answer of a turn that answered are the transcript's,
  not written again.
- A text and a rejected draft keep their first lines (20 lines, 2 KB). Those
  a request whose stream broke during a call wrote keep their last lines too
  (the same bounds), with the bytes between them: a page of a turn read back
  shows the two ends with a line saying what lies between, since the end of
  what a broken stream wrote is what says whether it was whole.
- A thought keeps both ends always, and the thought itself when it matters.
  It is kept as a version line of its own, `{"thought": "…"}` under a key of
  its own (`Version::of_thought`), the thought redacted whole and cut to its
  first 64 KB (`PIECE_BYTES`), which the turn's line refers to by key
  (`BlockRec::Thinking.whole`, additive: no schema bump) with the redacted
  thought's length before that cut (`whole_of`), so a reader knows whether the
  cut took part of it. A page of the turn read back shows the thought whole
  (and a line saying how much of it was not kept, when the cut took some).
  The line stays out of the turn's line, so a turn past `TURN_MAX_BYTES`
  keeps it, and a trim of the record drops it with its turn. A thought the
  two ends cover whole has no version line. Which thoughts are kept whole:
  - Always, whatever they cost: those of a request that did not answer (the
    run stopped its stream: a thinking cut, or a repeat of the thought or the
    reply; it failed or its stream broke; or the turn was cancelled while it
    ran, so it has no end) or that ended at the length limit (`MaxTokens`).
    Where the log's parts and the turn's blocks cannot be paired to tell which
    request wrote which thought (their counts differ), and some request of the
    turn ended so, every thought of the turn is kept whole: a thought lost is
    worse than bytes kept.
  - Otherwise, those of 8 KB or more (`WHOLE_THOUGHT_BYTES`), while they fit
    256 KB a turn (`WHOLE_THOUGHTS_BUDGET`, each counted at its 64 KB cut or
    less), the newest first, since a loop that ran long is usually late in the
    turn. The first to be left out is the oldest.
- A request keeps what the repeat watches saw of its stream (`WatchReport`, in
  its log entry's `watch`, sent with the end of the request and ignored by
  frontends): the version of the rules (`REPEAT_RULES`), the thinking
  allowance and `max_tokens`, how many bytes of thought and of text arrived,
  and for each of the two streams whether its watch went off and where (a
  tool call written as text, in a fence or not, or a call the model began),
  whether it ended inside an open fence, the line said most often, the
  longest run of whitespace and what its stale meter's four bars counted at
  most, and where (the streak, cut at 100 words, the tally, cut at 300 words,
  the chorus, cut at 35 lines, and the template bar, cut at 40 lines, in the
  thinking; the reply's only records);
  and, when a watch cut a loop, the rule that found
  it, where it began, its period and copies, and its first 200 characters.
  It describes only: it changes nothing a watch does. A report that does not
  read back (a rule or field of another build) reads as none, and never costs
  the turn.
- A request whose stream broke during a tool call keeps what it held: the
  server's own error (its code, `invalid_tool_call` for oMLX, and its message)
  and each call the server delivered first, by name and the first 2 KB of its
  arguments with their size (`StreamBreak`, redacted whole before it is cut,
  each part bounded). The reply the run sends again is never in the
  conversation, so this is the only place it stays.
- A request's tokens are a count only when the server reported them
  (`usage_reported`, as `cache_reported` says it of the cache; a record
  without it reads a request with any count as reported). A stream that broke
  before its closing frame often reports none, and its usage is zero and not
  known, never a count of zero: a page says `not reported`, on the side
  that is zero when the other was reported (Anthropic's `message_start` sends
  the input and a zero output). The turn's facts say how many requests that
  streamed leave their totals out.
- A call's arguments are kept up to 2 KB, else not at all. Its result is kept
  as its envelope with every text cut to its first lines and every list to 20
  items, so its size, status and exit code read the same; a call lulu held
  back (`agent::Held`) is recorded `error` with a `held` kind beside it, an
  additive field (schema 1: a build without it reads the failure it was, and
  a kind a later build adds reads as none here, the failure it was recorded
  as, rather than dropping the turn's steps); an edit's or a
  write's file before and after is dropped (the line counts are kept, and the
  Changes tab shows what a session wrote), and the path of its spill in the
  tool cache is kept when it has one. Progress lines are dropped, except a
  failed call's partial output.
- Per session the record holds at most 2 MiB and 100 turns
  (`TRACE_MAX_BYTES`, `TRACE_MAX_TURNS`). Past either it is rewritten with the
  newest turns, down to 75 % of the bound counting every line it keeps (the
  turns, the versions they need and their `after` lines); a turn the
  transcript no longer holds (compacted away, edited) goes then too, and a
  transcript that cannot be read holds every run, so the bound still holds.
  The newest turn is always kept: a record is never cut to nothing, and its
  versions go first when it alone is past the bound.
- One turn's line keeps at most 512 KiB (`TURN_MAX_BYTES`): a turn of
  hundreds of calls keeps less, in stages that lose the least evidence first.
  A result a call printed once already is its row (what the tenth identical
  poll says is nothing new); then every call's result is its row but for the
  last 40 calls' and every failed call's; then what each request was sent and
  each text past its first line; then the same with the last 10; then every
  result is its row, a failed call's too; last the calls' arguments, a
  broken stream's too. Its pages say what was not kept.
- A turn with no footer of its own (it failed, was cancelled or ended
  incomplete, so it has no `Done`) still says what it spent: its log's
  `totals` and a `stats` object (`in_tok`, `out_tok`, `unreported`,
  `elapsed_ms`) are the sum of its requests' tokens. A turn that answered has
  its footer, and no `stats`. The field is additive (schema 1) and is not
  drawn when the record is read back.

**Scrubbed.** Memory redacts every string of every line on its way to disk
(`redaction::scrub_text`), a tool's description and schema included. A text
the record cuts is redacted before it is cut, so a secret the cut would
split is never half kept.

**Who writes it.** The session layer. Every event it sends a frontend passes
an `EventSink` that folds it into a reducer of its own for the session (a
`Recorder` in the session's state: the same `Transcript` every frontend
runs), and an approval's answer settles it as a frontend's does
(`Transcript::answer_question`, which `input::question::Prompt::settle` uses too).
When a turn whose conversation was saved ends (done, cancelled, incomplete or
failed), its line is written before its `TurnIdle` goes out, so a frontend
that opens the session next finds it. A turn not saved (no session id, no
memory) keeps none. A crash mid-turn writes no line; a line cut short is
passed over, and the next write starts on a line of its own. The events
reach a frontend in the same order and at the same time as without it,
except `TurnIdle` (and a change between turns), which waits for its line to
be written, never longer than two seconds: past that it goes on, and the
write finishes on its own, whole or not at all. Every write takes
`<id>.trace.lock`, so two processes on one session (the terminal and the
app) never lose a line between one's read and the other's rewrite; a
version the record holds is not written again, whoever wrote it, and one a
trim let go is written again when a turn refers to it. A link in the
record's place is not followed.

**Not recorded.** Your own `!cmd`, and the window's own runs (a revert or a
commit from the Changes tab, `Transcript::window_run`), reach only the app's
reducer, never the session layer, so a recorded turn has no node for them.

**How a saved turn is read back.** A turn is matched to its line by the
`run_id` its messages carry (the user message's, else the answer's), never by
position; a turn written twice is the later line.
`Transcript::replay_recorded(message, answer, run, &Recorded)` puts the reducer
in the state a live turn ends in: the same blocks, trace, walk and pages, with
real times of day, the node ids keeping their gaps. Where the record did not
keep something, the step's page says so (`Transcript::not_kept(step)`, drawn by
`detail::not_kept`: `present::TEXT_NOT_KEPT`, `ARGS_NOT_KEPT`,
`OUTPUT_NOT_KEPT`, and `output_saved_at(path)` for a spill). The Prompt node of
a recorded request reads what it was sent back from the record's versions. A
turn with no readable record (saved before the record was kept, let go past
the bound, a line that does not read or is of another version, a body of
another schema) is replayed as the transcript holds it: your message and the answer
(`Transcript::replay_saved`, `TurnView::saved`). A record missing, cut short
or garbage never stops a session from opening.

**What each frontend shows.** The app, the TUI and an editor show an
earlier turn's steps. Each puts a turn back the same way
(`Transcript::replay_turn`: from its record where it has one, else your
message and the answer), after the `!cmd` runs saved into its message, which
each shows as its own step.

- The app replays every turn, from its record where it has one. A recorded
  turn is drawn as it ran: Chat folds it to `N steps · time` and unfolds it
  into its step rows, and the Trace view draws its nodes. Over each run of
  saved turns with no record it says once `present::UNRECORDED` (`Saved
  without a record of the steps: only what you said and what lulu
  answered.`): in Chat a row before the run (`RowId::Saved`), in the Trace
  view one quiet row (`Plane::notices`). The Changes tab lists the files of
  the io record, as for any session.
- The TUI, on `/resume` or `lulu --session <id>`, reads every turn back as
  the app does and prints the last 10 under the notice `Session loaded:
  <id>.` (`tui.md` §9.4, Resume): a recorded turn folded to `▸ N steps · +A
  −D · time` when its work is three rows or more, then its answer and
  footer; `present::UNRECORDED` once over each run of turns with no record;
  the turns before the last 10 as `… N earlier turns`. `ctrl+o` opens the
  steps of every recorded turn; the input history holds your messages.
- ACP's `session/load` replays every turn ([acp.md](acp.md) §9.4): a
  recorded turn as it was sent live, its steps as tool calls between your
  message and the answer, then its footer; `present::UNRECORDED` once over
  each run of turns with no record, as one `agent_message_chunk`. `/resume
  load` replays nothing and says so in its reply (`present::SAVED_KEEPS`).
- One-shot continues a session with `--session` but prints none of its turns,
  so it has nothing to say.

`SAVED_KEEPS` says what `/resume load` shows an editor, never that a session
keeps no more.

**With the session.** Deleting a session removes `<id>.trace` with the
log, and so do the store's prune past 500 sessions and its sweep of the
records whose log is gone; archiving and restoring move nothing. A
headless or ACP `/clear` deletes the session, record included; the TUI's
`/clear` starts a new id and the old session keeps its record. Compaction
never touches the record. A resumed session's turns are appended to the same
file, and what changed before its first new turn is written as an `after`
line of the record's last turn.

**What else is on disk.** The memory capability also owns, in the workspace
folder `.lulu/sessions/<id>/` (deleted with the session):

- `events.jsonl`, the execution journal: a line per tool run (the tool, its
  target (a command line or a path, up to 160 characters), exit code, status, a
  180-character summary of the result, a timestamp, and for a call the gate
  refused what the guard found in it,
  [approvals.md](approvals.md#what-the-records-keep-of-a-refused-call)), and a line for a turn that
  errored, was cancelled or ended incomplete, by `run_id` (a stop that ended
  the run's background job names it: `status: job_stopped` and the job's
  command). It is schema-versioned and bounded (400 lines, 512 KiB). The
  command line is not scrubbed;
- `tool-cache/`, the full output of any tool result over the spill threshold. The
  marker in the result names the file relative to the workspace, and a model
  may read the leading `.lulu` as the home folder's, where the same id has a
  transcript and no tool cache. A `read` of a path that ends with one of this
  session's spill paths, with nothing at it and the spill in the workspace, is
  refused with the path to pass (`read::misplaced_spill`): `No file at that
  path: the saved output is in the workspace, not there. Pass path
  ".lulu/sessions/<id>/tool-cache/<file>".` It is not served from the
  workspace instead: the gate judged the path as written;
- `changes/`, the io record's bases ([below](#the-working-set-the-files-a-sessions-tools-wrote)).

**What a stopped or failed turn saves.** An aborted run returns no messages, so
the saved pair is the user's request and a marker (`<turn_cancelled>` for a stop,
`<turn_errored>` for a failure), and what the turn did would be lost with it.
The journal is what survives: the bundle reads it when it records the turn
(`record_unfinished_turn`) and the marker lists what the turn did before it
stopped, one line per tool call that finished in the run
(`history::run_digest`, rendered as the journal's own `history_lookup` lines): the
newest 12, each cut to 200 characters, and a count of the earlier ones. A turn
that finished no call says so; when the journal holds nothing of the run, the
marker says nothing of what ran. A stop that ended a job says which. The next
message after an unfinished turn does not read the marker: the turn's messages
are left out of its view and the `<lulu_notice kind="unfinished_turn">` note
stands in for them ([weak-model guards](weak-model-guards.md#lulus-notes-wear-one-label)),
so the same lines, from the same digest of every run that worked on the question,
go into that note too. A later turn reads the marker in the history. The lines
are listed with any marker tag in them made inert, and
`conversation/tests/markup.rs` pins the marker's bound and that it uses only listed tags.

Memory's recall puts the session's task state and its spills back in front of
the model before every request after a resume, less what the request already
shows ([the system prompt](system-prompt.md#the-tail-says-nothing-the-request-already-says)),
and `history_lookup` queries the
journal (a deferred tool: the tool-search note names it, and its first call
loads it). That is the model's way back to a past turn; the record is the
window's.

**Why the record, and not the journal.**

- The journal is not a record of a turn, and nothing is drawn from it. It is
  trimmed to 400 lines, so an old turn loses its lines first; it is lossy (no
  thoughts, no order against the text, a 180-character summary, no diffs); and
  it is workspace-writable input, which is fine as a hint to a model that
  checks it and not as the source of rows a window draws as fact. The io
  record drops a loaded line that names a path outside the workspace for the
  same reason.
- The record is one more thing for memory to own, and each part of that is
  paid: it is versioned (the envelope's `TRACE_VERSION` and the body's
  `RECORD_SCHEMA`; a line of another is a turn with no record), bounded
  (above), left alone by compaction (a compacted turn's line stays until the
  bound lets it go, and is never drawn, since no message of the transcript
  carries its run), not searched (search reads the transcripts only), and
  deleted with the session.

## Compaction rewrites memory's store

The `HistoryMaintainer` (the `compaction` capability, a sibling of `memory`)
loads the transcript through `SessionMemory`, decides, and saves an accepted
rewrite back in one save (a `history` record appended to the log,
[how a session is stored](#how-a-session-is-stored)). The bundle prepares a pass
(`AgentBundle::history_maintenance`). The session layer only drives it and
relays `Compacted`; it never holds a snapshot or commits a rewrite.

## The working set: the files a session's tools wrote

The io capability records, per session, every file its `write` and `edit` tools
changed, in `SessionState` (never a process static). A review pane's Changes
tab (`app.md` §14) lists exactly this record, never `git status`, so a change
made in an editor is not claimed.

- Per path it keeps the **base**: the content the session first saw (what its
  first `read` returned, else what was on disk just before its first write; a
  file that did not exist has no content), the number of writes, and a digest
  of what the session last left there. What a file is now is read from disk
  when asked, inside the workspace, so a diff and a revert are against the
  truth. A file bigger than 4 MiB is listed but its base is not kept: it can
  be neither diffed nor reverted.
- A file is a change while its content differs from the base: `M` modified,
  `A` added (the path did not exist), `D` deleted (the file is gone). A file
  the session put back is no longer one.
- **A `bash` run that writes files is not tracked**: the shell is opaque. Nor
  is a change made outside the session's tools.
- A write is recorded **before** the file is touched, so a turn cut short
  cannot leave a file the record misses; a first write that fails leaves the
  record again.
- Frontends reach it through ops, never the bundle: `AgentOp::WorkingSet` (the
  changed paths with kind and line counts) and `AgentOp::FileSides` (a file's
  base and current content) are answered at once, even mid-turn;
  `AgentOp::RevertChange` waits for a running turn to settle, so a tool still
  writing the file cannot undo it. `AgentOp::WatchChanges` asks to hear of each
  change to the record from then on, as `AgentEvent::WorkingSetChanged` (the
  row the file now makes, or none when it no longer differs): a frontend reads
  the list once and keeps it by these, so it never asks again to learn what
  moved. The record works nothing out for a session nobody watches, and for one that is
  watched it reads and compares a changed file a moment after the write (a burst
  of writes to one file is compared once), off the tool's path. A file a `bash`
  run changes is not announced (the shell is opaque): a frontend that wants it
  right reads the list again after a turn that ran `bash`. A session
  boundary ends the watch (the record goes with the session's state); the
  frontend asks again.
- A revert is a write of the session's. `AgentBundle::revert_change` (the only
  way to one: the SDK hands out no ungated handle) asks the permission gate
  for a call named `revert` that says `restore` (with the content) or
  `remove` (a file the session created), over the session's approval route.
  It fails safe: no gate that allows it, or a channel that defers, writes
  nothing. No session rule covers a revert (`SessionRule::for_call` gives it
  none): each puts back a different file, so every one is asked, and its
  question offers allow once and deny only. The record keeps the revert like
  any other write.
- **The model is told.** The base is what the session first saw, so a revert
  also drops an editor's change made between the session's read and its first
  write (the record notes it, `FileSides::outside`, with a change made after
  its last write, found by comparing what the session last left with the disk;
  a revert clears the first, since it puts the base back),
  and the model's next `edit` could build on content that is gone. The bundle
  writes the revert down in the session's state, and the next request carries
  one line per revert at its tail (`agent::present::reverted`, `removed`: the
  file's name, and that its content is as the session first saw it, or that it
  was removed). The note stays until the model has answered a request that
  carried it: a stream that failed, was cancelled or was cut to ask again, a
  `/retry` and a compaction leave it for the next request, and it goes once
  after. It goes in every frontend's request, since the revert is
  the SDK's.
- A frontend can also run one shell command through the same shell the `bash`
  tool uses (the review pane's commit): `AgentOp::RunShell` waits for a running
  turn to settle like a revert, and `AgentBundle::run_shell` gates it as a
  `bash` call (see [Approvals](approvals.md)). It runs in the session's
  working directory with the tool's timeout and secret scrubbing, and answers
  with the tool's result string. A `Cancel` while it waits answers
  `Denied("cancelled")`. The shell provider is a singleton resource.
- The record is saved with the session (`SessionLayout::changes`, a folder):
  each base is a file of its own named by its digest, and `index.jsonl` gets a
  small line per step, so a write never rewrites the record. `/resume` loads
  the index (not the contents) off the session state's lock; compaction
  rewrites only the transcript and never touches it; deleting the session
  deletes it. The folder is writable by the session's own tools, so a loaded
  line that names a path outside the workspace, or a content file that does
  not match its digest, is dropped.
- The working-set provider is a singleton resource (a second one fails
  assembly, as a second session memory does).
- `/status` shows a `changed files` row in the TUI, over ACP and in one-shot
  (the app has no `/status`; it shows the count in a turn's footer and the
  files in the review pane): `none`, or the
  count with its kinds (`3 (2 modified, 1 added)`). It is counted from the
  record alone, with no file read, because `/status` is answered mid-turn: a
  file changed after the session's last write (by `bash` or an editor) is not
  seen there, while `AgentOp::WorkingSet` reads the disk.

## The context budget

Context-budget thresholds come from `capabilities_core::WindowPlan`. Never
introduce a free-standing fraction constant.
