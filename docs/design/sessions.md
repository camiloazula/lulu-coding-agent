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
  and results dropped) and saves them through the memory resource.
- Between turns the conversation lives only in memory's store. Never cache it
  in the session layer or in a frontend, and no session-layer function reads or
  writes it.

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
  file that did not exist has no content), and the number of writes. What a
  file is now is read from disk when asked, so a diff and a revert are against
  the truth. A file bigger than 4 MiB is listed but its base is not kept: it
  can be neither diffed nor reverted.
- A file is a change while its content differs from the base: `M` modified,
  `A` added (the path did not exist), `D` deleted (the file is gone). A file
  the session put back is no longer one.
- **A `bash` run that writes files is not tracked**: the shell is opaque. Nor
  is a change made outside the session's tools.
- Frontends ask through `capabilities_core::WorkingSet`
  (`AgentBundle::working_set`): the changed paths with kind and line counts, a
  file's base and current content, and a revert. A revert is a write of the
  session's: `AgentBundle::revert_change` runs it through the same permission
  gate as a `write` call (so it fails safe: no approval channel, no write) and
  the record keeps it like any other write. Reverting a file the session
  created removes it.
- The record is saved with the session (`SessionLayout::changes`, written on
  every write), so `/resume` keeps the working set. Compaction rewrites only
  the transcript and never touches it; deleting the session deletes it.
- `/status` shows a `changed files` row in every frontend: `none`, or the
  count with its kinds (`3 (2 modified, 1 added)`).

## The context budget

Context-budget thresholds come from `capabilities_core::WindowPlan`. Never
introduce a free-standing fraction constant.
