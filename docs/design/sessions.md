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

## The context budget

Context-budget thresholds come from `capabilities_core::WindowPlan`. Never
introduce a free-standing fraction constant.
