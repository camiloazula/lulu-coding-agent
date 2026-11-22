# Sessions, history and compaction

Who owns a session, how a turn is recorded, and how a long conversation is
compacted.

## A session has one owner: the memory capability

Session ids, transcripts, and every session path (spills, artifacts, the events
journal) come from the memory capability's `capabilities_core::SessionMemory`
resource and its `SessionLayout`. Never build a `.lulu/sessions` path by hand.
A picture a tool returns is a file in `SessionLayout::images`: an MCP server's
`image` block is written there as `<tool>-<n>.<ext>` and the tool's result
names the path, which the model gives to `describe_image`
(`capability-mcp`, `max_image_bytes`). The block in the result carries the
same `path` and `bytes` a screenshot tool returns, and no more: the
screenshot has no display-only fields, and no frontend draws a picture from a
tool result yet, so both show as an ordinary tool row. A picture card for a
tool's image is not built (decided on #727).

- The session layer goes through the bundle: `reserve_session_id`,
  `open_session`, `clear_session`, and the turn methods.
- Frontends list, load for replay, and delete through the resource.
- Deleting a session removes its transcript and the workspace directory it last
  saved from. Others fall to memory's 7-day orphan sweep; logs fall to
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

- **Where it is kept.** The file backend writes the name to `<id>.title` beside
  the transcript (`<id>.json`), with the same owner-only mode. A save of the
  conversation (every turn, and a compaction) rewrites the transcript alone, so
  the name survives them and a reload of the store; naming rewrites no history
  and leaves the transcript's modified time alone, so it does not move the
  session in the list (which ranks by last save). Deleting or pruning the
  session removes its name with it, and a name that a delete raced past is
  removed by the next prune; a name with no transcript beside it is never read.
- **Who sets it.** `/title <words>` in every frontend (`agent::title::set`:
  the TUI, ACP and the app's composer say its outcome in the same words), and
  the app's sidebar, whose Rename edits the title in the row and saves it
  through the same function. The TUI's `/resume` list, ACP's `/resume list`
  and the app's sidebar and palette show the title.

## A session may run in a worktree

A session's `cwd` (`SessionMeta::cwd`) is the folder its agent worked in. For a
session in a worktree of its own (`agent::worktree`: the terminal's `lulu
--worktree`, the app's New session in a worktree) that is
`<workspace>/.lulu/worktrees/<name>`, on a branch `lulu/<name>`. The memory
capability stores it like any other `cwd` and knows nothing more; a frontend that
lists sessions by workspace reads a `cwd` with `.lulu/worktrees/<name>` in it as
its workspace's (`agent::worktree::of_cwd` and `belongs_to`; the app's
sidebar folds it, `app.md` §7), whether or not the folder is still there. Titling
the session renames its branch (`agent::title::set`). The memory capability
deletes no worktree; what leaving one comes to (another session in it keeps it,
a clean one goes unasked, one with files not committed asks, a session closed
with nothing saved takes its clean worktree and branch with it) is
`agent::worktree`'s one rule, which the app's sidebar and the terminal's
`/resume` delete follow (`app.md` §7).

## A session can be archived

`SessionMeta::archived` says a session was put away: out of every list, and
kept. `SessionMemory::set_archived(id, bool)` sets it (`MemoryError::NotFound`
for an id with no transcript, which a frontend says as "send a message first"),
and the memory capability owns it as it owns the title: one owner, nothing
added by a frontend.

- **Where it is kept.** The file backend writes an empty `<id>.archived` beside
  `<id>.title`, with the same owner-only mode. A save of the conversation
  rewrites the transcript alone, so the mark survives every turn and a reload
  of the store; archiving rewrites no history and leaves the transcript's
  modified time alone, so it does not move the session in the list. Restoring
  removes the file. Deleting or pruning the session removes the mark with it,
  and a mark that a delete raced past is removed by the next prune; a mark with
  no transcript beside it is never read.
- **The listing reports it and does not filter.** `list_sessions` returns
  archived sessions too, each with `archived` set, so one listing serves a
  frontend's list and its Archived view; search reads the same list. A frontend
  leaves archived sessions out of the list it shows through
  `agent::sessions::listed(memory, limit, archived)`, the one place that
  filters.
- **The words.** `agent::sessions::archive(memory, id, archived, in_use)` says
  the outcome in one set of words for every frontend, as `delete` does:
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
it owns the title and the archive mark. Decided on #539 (pin: yes); in the
app's sidebar a pinned session moves to a Pinned section that names its
workspace (`app.md` §7).

- **Where it is kept.** The file backend writes `<id>.pinned` beside
  `<id>.title`, with the same owner-only mode, holding the pin's place: one
  more than the latest pin there is. Pinning a pinned session leaves the file
  as it is. A save of the conversation rewrites the transcript alone, so the
  pin survives every turn and a reload of the store; pinning leaves the
  transcript's modified time alone, so it does not move the session in the
  list. Unpinning removes the file. Deleting or pruning the session removes the
  pin with it, a pin that a delete raced past is removed by the next prune, and
  a pin with no transcript beside it, or one that holds no number, is never
  read. The prune of the oldest sessions past the store's cap keeps a pinned
  one.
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
  list` keep them first. The terminal and an editor have no pin command yet.

## The agent is a pure appender of turn history

- Only mutate the current turn's tail; never mutate the caller-supplied prefix.
- The system prompt is injected per request and never stored in history.
- Every message the run appends is stamped with its `run_id` and, inside a
  session, its `conversation_id`. The run result returns them as
  `new_messages`.
- The bundle's conversation layer records durable cross-turn history as
  user/final-assistant pairs taken from `new_messages` (ids kept, tool calls
  and results dropped, [below](#a-saved-session-is-shown-as-your-words-and-the-answer-and-says-so))
  and saves them through the memory resource.
- Between turns the conversation lives only in memory's store. Never cache it
  in the session layer or in a frontend, and no session-layer function reads or
  writes it.

## A saved session is shown as your words and the answer, and says so

Decided on #488 (epic #483, decision 3): a frontend that opens a saved session
shows each turn as your message and its final answer, and says that is all it
shows. It does not draw what a turn did (steps, thoughts, diff counts, time, a
problem).

**What is on disk.** The transcript holds each turn as that pair, and nothing
else in it. Beside it the memory capability already owns, in
`.lulu/sessions/<id>/` (deleted with the session):

- `events.jsonl`, the execution journal: a line per tool run (the tool, its
  target (a command line or a path, up to 160 characters), exit code, status, a
  180-character summary of the result, a timestamp, and for a call the gate
  refused what the guard found in it,
  [approvals.md](approvals.md#what-the-records-keep-of-a-refused-call)), and a line for a turn that
  errored, was cancelled or ended incomplete, by `run_id`. It is
  schema-versioned and bounded (400 lines, 512 KiB). The command line is not
  scrubbed;
- `tool-cache/`, the full output of any tool result over the spill threshold. The
  marker in the result names the file relative to the workspace, and a model
  may read the leading `.lulu` as the home folder's, where the same id has a
  transcript and no tool cache. A `read` of a path that ends with one of this
  session's spill paths, with nothing at it and the spill in the workspace, is
  refused with the path to pass (`read::misplaced_spill`): `No file at that
  path: the saved output is in the workspace, not there. Pass path
  ".lulu/sessions/<id>/tool-cache/<file>".` It is not served from the
  workspace instead: the gate judged the path as written;
- `changes/`, the io record's bases ([above](#the-working-set-the-files-a-sessions-tools-wrote)).

Memory's recall puts the session's task state and its spills back in front of
the model before every request after a resume, less what the request already
shows ([the system prompt](system-prompt.md#the-tail-says-nothing-the-request-already-says)),
and `history_lookup` queries the
journal (a deferred tool: the tool-search note names it, and its first call
loads it). So the steps of a past turn are not gone and the model can find them;
the decision is only about what a frontend **draws** of a saved turn, and
`present::SAVED_KEEPS` says "shows", never that a session keeps no more.

Where it is said, once in each frontend and in the same words
(`present::SAVED_KEEPS`):

- the app replays the turns through the reducer (`Transcript::replay_saved`:
  `TurnView::saved` is set, the turn has no steps, lines or time, and holds no
  notice of its own); a folded replayed turn leaves empty the place where a
  live one says `3 steps · 8.1s`, and the notice `A saved session shows your
  messages and its answers, not the steps behind them.` is one row above the
  first saved turn. The Changes tab still lists the
  files of the io record (above), so what a past turn *wrote* is shown;
- the TUI shows no earlier turns on `/resume` or `lulu --session <id>` (the
  agent has them as context; the TUI fills the input history with your
  messages); the load notice, and a notice at startup for `--session`, carry
  the same sentence;
- ACP's `session/load` sends the sentence as one `agent_message_chunk` ahead of
  the replayed turns, and `/resume load` carries it in its reply;
- one-shot continues a session with `--session` but prints none of its turns,
  so it has nothing to say.

**Why not draw steps from the journal** (or from a new record of what a turn
did, replayed through the reducer):

- The journal is not a record of a turn. It is trimmed to 400 lines, so an old
  turn loses its lines first; it is lossy (no thoughts, no order against the
  text, a 180-character summary, no diffs); and it is workspace-writable input,
  which is fine as a hint to a model that checks it and not as the source of
  rows a window draws as fact. The io record drops a loaded line that names a
  path outside the workspace for the same reason.
- It feeds recall, not the reducer. A step the reducer never saw needs a second
  input with the rules of every block kind, to show a count of steps and a time
  on a folded row. A record made for the reducer instead is one more thing for
  memory to own, version, bound and keep in step with compaction (a compacted
  turn whose steps remain), search and delete.
- Its value is small: the words are in the transcript, the files a turn wrote
  are in the io record and its Changes tab, and the model reads the rest back
  itself.

A later change may replay steps from `events.jsonl` (`docs/backlog.md`); it
would read through the memory capability, treat a line as untrusted, and say
what the journal could not keep.

## Compaction rewrites memory's store

The `HistoryMaintainer` (the `compaction` capability, a sibling of `memory`)
loads the transcript through `SessionMemory`, decides, and saves an accepted
rewrite back in one atomic save. The bundle prepares a pass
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
  (the app has no `/status` yet; it shows the count in a turn's footer and the
  files in the review pane): `none`, or the
  count with its kinds (`3 (2 modified, 1 added)`). It is counted from the
  record alone, with no file read, because `/status` is answered mid-turn: a
  file changed after the session's last write (by `bash` or an editor) is not
  seen there, while `AgentOp::WorkingSet` reads the disk.

## The context budget

Context-budget thresholds come from `capabilities_core::WindowPlan`. Never
introduce a free-standing fraction constant.
