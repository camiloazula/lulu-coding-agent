# Sessions, history and compaction

Who owns a session, how a turn is recorded, and how a long conversation is
compacted.

## A session has one owner: the memory capability

Session ids, transcripts, and every session path (spills, artifacts, the events
journal) come from the memory capability's `capabilities_core::SessionMemory`
resource and its `SessionLayout`. Never build a `.lulu/sessions` path by hand.

- The session layer goes through the bundle: `reserve_session_id`,
  `open_session`, `clear_session`, and the turn methods.
- Frontends list, load for replay, and delete through the resource.
- Deleting a session removes its transcript and the workspace directory it last
  saved from. Others fall to memory's 7-day orphan sweep; logs fall to
  `logger.retention_days`.
- A frontend never deletes the session it is talking to while a turn runs (the
  turn's save would bring it back). Deleting it when idle moves the frontend to
  a fresh session id.
- A frontend owns which session it is talking to and names it on every op.
  Neither the session layer nor the bundle keeps a "current" session.
- The session layer's headless `/clear` deletes the named session (a frontend
  like ACP keeps its id across a clear). The TUI's `/clear` instead starts a new
  id and keeps the old session.

## The agent is a pure appender of turn history

- Only mutate the current turn's tail; never mutate the caller-supplied prefix.
- The system prompt is injected per request and never stored in history.
- Every message the run appends is stamped with its `run_id` and, inside a
  session, its `conversation_id`. The run result returns them as
  `new_messages`.
- The bundle's conversation layer records durable cross-turn history as
  user/final-assistant pairs taken from `new_messages` (ids kept, tool calls
  and results dropped, [below](#a-session-saves-your-words-and-the-answer-and-says-so))
  and saves them through the memory resource.
- Between turns the conversation lives only in memory's store. Never cache it
  in the session layer or in a frontend, and no session-layer function reads or
  writes it.

## A session saves your words and the answer, and says so

Decided on #488 (epic #483, decision 3): a session does **not** also save what
a turn did. The transcript holds each turn as your message and its final
answer, and nothing else is saved beside it: no steps, no thoughts, no diff
counts, no time, no record of a problem. A session opened from disk shows
exactly that, and every frontend that opens one says so in the same words
(`present::SAVED_WORDS_ONLY`, `present::SAVED_KEEPS`):

- the app replays the turns through the reducer (`Transcript::replay_saved`:
  `TurnView::saved` is set, the turn has no steps, lines or time); a folded
  replayed turn says `saved words only` where a live one says `3 steps · 8.1s`,
  and an open one ends in the notice `A saved session keeps your messages and
  its answers, not the steps behind them.` The Changes tab still lists the
  files of the io record (above), so what a past turn *wrote* is not lost;
- the TUI and ACP show no earlier turns on `/resume` (the agent has them as
  context; the TUI fills the input history with your messages), and the notice
  the load leaves carries the same sentence;
- one-shot has no resume.

Why not a record of what a turn did (a compact file beside the transcript,
owned by memory, ignored by compaction, replayed through the reducer):

- **It would break the reason tool output is dropped.** Tool calls and results
  stay out of durable history on purpose: they are large, they can hold file
  contents, command output and secrets that redaction only removes from a
  *request*, and the model never needs them again. A step's meta (`Read
  src/lib.rs`, `Run cargo test`, its size) is that output's summary, and a
  command line itself can carry a token. Saving them is saving what was
  dropped, in a smaller file.
- **It is a second thing to own and keep right.** A new file per session means a
  schema and its versions, a bound on its size per turn and per session, the
  orphan sweep, delete, search, the sessions list, and compaction having to
  leave it alone while it rewrites the transcript beside it; each is a way for
  the record and the transcript to disagree (a compacted turn whose steps
  remain). The reducer would also need a second input for a settled step that
  never ran, with every block kind's rules.
- **Its value is small.** What matters of a past turn is kept already: the
  words are in the transcript, the files it wrote are in the io record and its
  Changes tab, and the model's context is the pairs. What the record would add
  is a count of steps and a time on a folded row.

If a session ever saves what a turn did, that is a new design: it would be a
record of the memory capability's (one owner), carry no tool output, stay
bounded per turn, and be dropped by deletion and left alone by compaction;
this page would change with it.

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
  writing the file cannot undo it.
- A revert is a write of the session's. `AgentBundle::revert_change` (the only
  way to one: the SDK hands out no ungated handle) asks the permission gate
  for a call named `revert` that says `restore` (with the content) or
  `remove` (a file the session created), over the session's approval route.
  It fails safe: no gate that allows it, or a channel that defers, writes
  nothing. A session rule the user keeps for it covers reverts only, never the
  model's `write`. The record keeps the revert like any other write.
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
