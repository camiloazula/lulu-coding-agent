# ACP: how a turn reaches an editor

Status: describes `clients/acp` as of the ACP parity roadmap's PR 3
(2026-10). Each later row of that roadmap rewrites the sections it changes.

The TUI is the source of truth for every lulu UI (`tui.md`, "the spec").
ACP (`clients/acp`, what an editor such as Zed talks to) shows the same turn
through the Agent Client Protocol's `session/update` notifications: user,
agent and thought chunks, tool calls and their updates, permission requests
and the advertised command list. This file says, for each component of the
spec's §9 that ACP shows, what goes over the wire. Words an editor reads
that the TUI also shows come from `agent::present` (`sdk/agent`); a word
only ACP says is named here.

ACP holds answer text until its segment ends (a tool call, a thought, the
end of the run): grounding, a draft gate, is loaded by default, and ACP
cannot take back a chunk it sent. Thoughts stream live.

## §9.4 Your message

The editor draws the prompt it sent; ACP echoes nothing during a turn. On
`session/load` the saved transcript replays (`history.rs`), each user
message as one `user_message_chunk`.

## §9.5 Reasoning

Each `ThinkingDelta` is an `agent_thought_chunk`, sent as it streams, after
any held answer text. ACP has no fold; the editor folds thoughts itself.

## §9.6 Step

`ToolStart` is a `tool_call`: its id is the call's, its title the step's
words from the tool's label (`Read src/main.rs`, never a tool id), its kind
from `translate::tool_kind`, status `in_progress`, the arguments as raw
input. ACP keeps each call's tool, words and start instant.

`ToolEnd` is a `tool_call_update` (`step::settled`): `completed` or
`failed`, the parsed result as raw output, and a title that is the step's
words and meta joined by ` · ` (`present::meta`: the size, then the time
since the call started), `Read src/main.rs · 112 lines · 12ms`, `Run cargo
test · exit 101 · 2.1s`. ACP has no meta field, so the title carries it.
Its one content:

- an edit or a new file: its diff (§9.7);
- a failure: the rows the TUI's `└` lines show (`present::output`: a
  run's last 3 lines of output, else its error), one per line;
- anything else: the result's summary (`translate::tool_result_summary`:
  the error, else the summary, else the raw body cut at 500 characters).

A replayed call (`session/load`) is the same pair, with the label built
from its saved name and arguments; a replay has no timings, so its title
carries the size alone (`Read src/main.rs · 112 lines`). An end whose start
ACP never saw keeps its title and carries the summary.

`!cmd` runs the user's own command (`terminal.rs`): in the editor's
terminal when it offers one, else locally, reported as a tool call titled
`$ <command>` with its whole output.

## §9.7 Edit and diff

A successful `edit` or `write` whose result carries the file's text ends
with `ToolCallContent::Diff`: the path (made absolute against the thread's
working directory, as ACP asks), the old text (none for a new file) and the
new text (`present::file_change`). A `write` that replaced a file is
titled `Edit`, as its card asked; a new file stays `Create`. The editor
draws the diff and its counts itself, so the title carries no `+N −M`. A
result the sandbox cut short carries its summary instead, as the TUI then
draws a plain step row. On `session/load` the path is made absolute against
the folder the editor reopens the session from (the load request's, which
`session/list` filtered it under).

## §9.8 Assistant text

Answer text is held and sent as one `agent_message_chunk` when its segment
ends. A draft a capability rejects (`DraftRejected`) goes to the thought
stream as `↻ <capability> rejected this draft: <reason's first line>`
followed by the draft itself, never into the message. A turn ends with no footer.

## §9.9 Notice

A command's result is an `agent_message_chunk` with its text (often a
markdown table). `Compacted` is not relayed (`is_turn_event` drops it).
A command's error reads `⚠ <message>`.

## §9.10 Problem states

| State | What ACP sends |
|---|---|
| Incomplete turn | The narration as a thought, then `⚠ <notice>` (`TurnIncomplete::notice`) as a message; `StopReason::MaxTokens` for a reply cut off at the length limit, else `EndTurn` |
| Error | `⚠ <message>` as a message, `StopReason::EndTurn` |
| Stopped by you | No text; `StopReason::Cancelled` |
| Draft rejected | See §9.8 |
| Agent stopped | The prompt request fails with an internal error (`agent channel closed`) |

## §9.11 Question card

An `ApprovalRequest` is a `session/request_permission` on the call's own id,
titled as its `tool_call`, with the card's choices in its words
(`agent::present`): `Allow once` (`allow`, allow once), `Allow <rule> for
this session` (`allow_session`, only when the call has a session rule) and
`Deny, and tell Lulu why` (`reject`). Anything but an allow, a cancelled
request included, is a deny. A deny stops the turn, as the card's does:
ACP sends the deny, then `AgentOp::Cancel` (`AgentOp::answer_approval`,
the TUI's ops too), marks the call `failed` (the stop can land before the
call's end; a `ToolEnd` that still arrives repeats it), relays what the
turn still sends up to its `TurnIdle`, and ends the prompt
`StopReason::Cancelled`, normally with no answer text (a turn that
finishes before the stop lands keeps its answer; the stray stop is a
no-op when idle). The
next prompt is the reason, and resumes the turn as the TUI's next message
does.

## §9.17 Aside

Not offered: `/aside` is a TUI command (`CommandScope::Tui`).

## §10 Commands

ACP advertises its own table (`commands/catalog.rs`
`ACP_LOCAL_COMMANDS`) merged with the agent's and capabilities' commands,
less every `CommandScope::Tui` entry. Its own names are `/permissions`,
`/thinking` and `/session` (`list`, `load <id>`, `delete <id>`; a delete
does not ask). It does not know `/mode`, `/effort`, `/resume` or `--save`.
`/help` lists the commands as markdown; panel commands (`/logger`,
`/telemetry`, `/websearch`, `/browser`, `/capabilities`) print their
settings as a table.
