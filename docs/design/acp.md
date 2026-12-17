# ACP: how a turn reaches an editor

A change to what ACP sends changes this file with it.

The TUI is the source of truth for what a terminal or an editor shows (`tui.md`,
"the spec"); the app has its own spec, [app.md](app.md).
ACP (`clients/acp`, what an editor such as Zed talks to) shows the same turn
through the Agent Client Protocol's `session/update` notifications: user,
agent and thought chunks, tool calls and their updates, permission requests
and the advertised command list. This file says, for each component of the
spec's §9 that ACP shows, what goes over the wire. Words an editor reads
that the TUI also shows come from `agent::present` (`sdk/agent`); a word
only ACP says is named here.

ACP holds answer text until its segment ends (a tool call or approval, the
end of the run): grounding, a
draft gate, is loaded by default, and ACP cannot take back a chunk it sent.
Thoughts stream live, except one that arrives behind non-blank held answer
text, which waits behind that text, in order, so a rejected draft (a gate's,
or a thinking cut-off) is never sent as a message because a thought or a
notice followed its first piece. What is held, and what may go, is the turn
reducer's (`agent::turn`, [frontends.md](frontends.md)); ACP maps the blocks it
releases to chunks. If the agent goes away mid-turn, a permission request
open or just answered included, the calls still running are settled as
stopped, the held text, thoughts and notices are not sent, and the prompt
ends with the agent-stopped problem and `end_turn` (§9.10).

Every user, agent and thought chunk names its message (`messageId`, stable in
ACP v1 and in the pinned schema crate, 1.9.1; `message.rs`), and the chunks
of one message share it, so an editor can tell the answer from the notice or
the footer beside it, and copy the answer alone, without leaning on blank
lines and order. lulu sends most messages whole, as one chunk (an answer's
segment, a notice, a problem, a command's reply, the footer), and each such
chunk is a message of its own, `lulu-message-<n>`. A thought streams in
pieces: the pieces of one thinking block share the id it began with, until
anything else the thread shows (another chunk, a tool call) is sent. A
replayed session names its messages by turn (§9.4). Whether an editor (Zed)
honours the id is not checked.

## §9.4 Your message

The editor draws the prompt it sent; ACP echoes nothing during a turn. On
`session/load` the saved transcript replays (`history.rs`), each turn read
by `agent::turn::saved_turn` and put back as the TUI and the app put it back
(`Transcript::replay_turn`): from the session's trace record of what it did
where the record has the turn ([sessions.md](sessions.md)), else your words
and the answer.

- **A recorded turn** is sent as it was live, its blocks through the mapping a
  live turn's go through (`turn::Wire`, `turn::call_start`): your message as
  one `user_message_chunk`, its thoughts (the first lines the record kept),
  the text before each call, each call as a `tool_call` (`in_progress`, its
  words, kind and kept arguments) and the `tool_call_update` that ends it in
  its place (§9.6: `completed` or `failed`, a held call `completed` and `held
  by lulu`, the title with the size and the time the record kept), the
  answer, then the footer thought, or the problem (§9.10; an incomplete turn's
  narration as a thought before it). A call the record kept as running (it
  never should) ends `failed` as stopped, so none stays in progress.
- **A turn without a record** (saved before the record was kept, or let go
  past its bound) is your words, then what the model's own history holds
  between (its calls and their results, where an old transcript kept them,
  ended as below), then the answer. Over each run of such turns one
  `agent_message_chunk` says so first, the TUI's and the app's words
  (`present::UNRECORDED`: `Saved without a record of the steps: only what you
  said and what lulu answered.`): a message, not a thought, since an editor
  folds thoughts. A session that reopens empty says nothing.

What a replay names is its own and the same at each load: a recorded turn's
calls are `lulu-saved-<run>-call-<n>` (a model's own ids repeat across turns,
`call_0`), and every chunk names its message by its turn's run, your message
`lulu-saved-<run>-you` and the others `lulu-saved-<run>-<n>` in order
(`lulu-saved-turn-<n>` for a turn whose messages carry no run). None of these
is an id a live turn gives out.

A `!cmd` that a session saved into a message (ACP never saves one, but the
terminal and the app do) is no part of that chunk: it is replayed before the
message as the call the editor saw for a live `!cmd`, an `execute` call titled
`Run <command>` and the update that ends it (`terminal::replayed_run`, id
`lulu-saved-shell-<n>`), `completed` or `failed` and without a time.

## §9.5 Reasoning

Each `ThinkingDelta` is an `agent_thought_chunk`, sent as it streams, after
any held answer text. ACP has no fold; the editor folds thoughts itself.

## §9.6 Step

`ToolStart` is a `tool_call`: its id is the call's, its title the step's
words from the tool's label (`Read src/main.rs`, never a tool id), its kind
from `translate::tool_kind` (`bash` is `execute`; `read` and `describe_image`
`read`; `write` and `edit` `edit`; the searches and maps `search`; the web
tools `fetch`; `use_skill`, `wait`, `stop` and every tool without an identity
`other`), status `in_progress`, the arguments as raw input. The title of a
`wait` or a `stop` names the command of the job it is about (`Wait for just
verify`), which the run reads from the session's board as the call starts;
the live output a `wait` reports (`ToolProgress`) is not sent, as no tool's is.
ACP keeps each call's tool, words and start instant.

`ToolArgsRewritten`, a gate (a plugin's) rewriting a call's arguments, is a
`tool_call_update` of the same call id with the new title (the step's words by
the arguments that run) and the arguments as raw input, no status: the call is
still in progress. ACP's turn also renames the step it settles as. The
question about the call comes after the update, and `ApprovalRequest` carries
the label and the arguments that would run itself: the
`session/request_permission` is titled by them, and its title is never
stale.

`HookRunning`, a plugin's hook that has run past 300 ms, is not sent: it is
the terminal's and the window's live-line word, and an editor has none.

`StreamQuiet`, the reply that began and has delivered nothing for 10 s, is not
sent either: the terminal's and the window's quiet row (`present::QUIET_CALL`)
says it, and an editor shows its own working state. Nothing is held back for
it, and a turn that goes on to end is the same as it was.

`RequestStart` and `RequestEnd`, where each request to the model begins and
ends with its own tokens, are not sent, nor what `RequestStart` says the
request was sent (its system prompt, tools and blocks): they feed the trace
of a turn, which ACP has no message for. The router hands them to the turn and the turn's
reducer applies them, so its trace is the same as any frontend's, and
nothing goes on the wire for them. The turn's tokens still reach the editor
in the footer. ACP also tells its reducer when the editor answers a
permission request (`Transcript::answered`), so a wait on the editor's user
is never counted as the call's time.

`Nudged` (lulu's own message to the model) and `Shed` (what a request was
shed of to fit) are not sent either: they feed the trace too, and the router
hands them to the turn, whose reducer applies them as it does `RequestStart`,
so its trace is the same as any frontend's. `ModelChanged` and
`ToolsChanged` (what a rebuild changed) come between turns, never during one,
so no turn hears them: the router passes them over (`is_turn_event`) and
sends nothing.

`ToolProgress`, the lines a running command (`bash`) has printed, is not sent,
as `UsageUpdate` and `ContextUsage` are not (§9.9): the editor shows the step
once, when it ends, with the result (`ToolEnd`), which holds the whole output.

`ToolCalling`, the model starting to write a call whose arguments still
stream, is not sent. ACP cannot take back a `tool_call` it announced, and the
run may discard a call before it runs (a malformed call it asks again for, a
reply it rejects), so a `pending` call sent for it could stand in the editor
for good. The call is announced by its `ToolStart`, once it is whole and
dispatched; the editor shows its own working state meanwhile.

A call's `ToolStart` comes before its `ApprovalRequest`: the session layer
sends the question in its place among the run's events, after everything the
run sent before it. A gated call is announced by its start (`in_progress`),
the request marks it `pending`, and the answer settles it (`in_progress`, or
`failed` on a deny). A request with no start of its own (a gated action of
the frontend's, not the model's) announces its call (`pending`). A turn that
stops (a cancel, a deny's stop, a failed run) with
a call still running settles it `failed`, `└ Stopped before it finished`
(`present::STEP_STOPPED`); a turn that finishes (`Done`) or ends incomplete
(`TurnIncomplete`) with a call that never reported a result settles it
`failed`, `└ Ended without a result` (`present::STEP_NO_RESULT`), ahead of the
footer or the problem. No call stays in progress after the turn.

A call's time counts from when its `ToolStart` reaches ACP, as the TUI's does.
The run sends the start before the gate asks, so the wait for the answer is
part of the call's time. What arrives during that wait (a hook's word) is held
until the answer, with the instant it arrived. A call announced by its request
counts from its start's arrival, if one follows, not from the request.

`ToolEnd` is a `tool_call_update` (`step::settled`): `completed` or
`failed`, the parsed result as raw output, and a title that is the step's
words and meta joined by ` · ` (`present::meta`: the size, then the time
since the call started), `Read src/main.rs · 112 lines · 12ms`, `Run cargo
test · exit 101 · 2.1s`. ACP has no meta field, so the title carries it.
A call lulu itself held back (`agent::Held`, `weak-model-guards.md`) is none
of these: ACP has no status for it, and it is no failure, so it ends
`completed`, titled `Read src/main.rs · held by lulu`, with lulu's one line for
the guard as its content and no raw output (the model's text is for the
model). A session replayed (`session/load`) takes a recorded turn's calls, held ones
included, from the record (§9.4); a turn read from the model's own history,
which cannot tell a guard's refusal from a failed call, takes the calls the
record names as held (`Recorded::held_calls`) and ends each as a live one
did; a session with no record shows what the model read.
Its one content:

- an edit or a new file: its diff (§9.7);
- a failure: the rows the TUI's `└` lines show (`present::output`: a
  run's last 3 lines of output, else its error), one per line;
- anything else: the result's summary (`translate::tool_result_summary`:
  the error, else the summary, else the raw body cut at 500 characters).

A replayed call (`session/load`) is the same pair. A recorded turn's has its
step's words and the time the record kept (`Read src/main.rs · 112 lines ·
12ms`); one from the model's own history has the label built from its saved
name and arguments and no timings, so its title carries the size alone
(`Read src/main.rs · 112 lines`). An end whose start ACP never saw keeps its
title and carries the summary.

`!cmd` runs the user's own command (`terminal.rs`) in the folder the editor
opened that thread in: in the editor's terminal when it offers one, else
(or when that terminal fails before it shows) as a run in `agent::commands::shell::Runs`
(`agent::commands::shell::run` inside), the one the TUI and the app make, with no copy of it
here. Either way the
call is titled `Run <command>` (`agent::commands::shell::local_run_label`) and starts
`in_progress`; the editor's terminal path ends it with its status and the
title with the time (`Run false · 5ms`). The fallback ends with the
step's own update (`step::settled`, the same words as any step, with the
`!cmd` rows of `present::output`): the title carries the time (`Run false ·
5ms`), the status is `completed` for exit 0 and `failed` for anything else,
and the one text is what the command printed, `exit 0` when it printed
nothing, `exit 7` or `exit 7: <output>` for a non-zero exit, `command timed
out after 120s` for a timeout, and `The folder of this session is gone
(<folder>); the command was not run.` for a missing folder, which runs
nothing anywhere else. The timeout is `agent::commands::shell::TIMEOUT`, 2 minutes,
the one the TUI and the app use, and the wait on the editor's terminal uses
it too. A thread the
server has no record of runs in the folder the server runs in, on both paths;
a relative folder is dropped on both (the fallback then runs where the
server runs). The folder goes to `agent::commands::shell::run`, so a folder the server lost reads as
gone like any other. The server's own tools
still work in the folder it was started in, so the two differ when the
editor opens a thread elsewhere.

`session/new` and `session/load` carry one folder, as the protocol has them;
the folder the server starts in finds its project ([projects.md](projects.md)),
so the tools work in all of a defined project's sources, as in the terminal.
A `session/new` or `session/load` folder outside that project does not change
it: the folder the server started in decides, also for a session saved in
another folder, which the terminal would open there
([sessions.md](sessions.md#a-saved-session-runs-where-it-was-saved)).

A `session/cancel` stops a `!cmd`, which the session agent's `Cancel` does
not reach (a `!cmd` is not the agent's turn). The cancel names a thread, and
it stops only that thread's prompts: the prompt that holds the prompt lock is
recorded while it runs, with its thread, and a cancel for another thread, or
with nothing running, does nothing to it, to a turn, an `/aside` or a `!cmd`
alike (a prompt still waiting for the lock is the next paragraphs'). The
fallback is a run in `agent::commands::shell::Runs`, the record the TUI and the app stop
their `!cmd` through: `Runs::start` begins it, `Runs::stop` is what the cancel
does to it, and `Runs::ended` takes how it ended, so the stop, the stopped
step's words and the time on it are built once, in the SDK, and ACP has no race
of its own around `agent::commands::shell::run`. There is one `Runs` for the server, not
one for each thread: the prompt lock lets one prompt run at a time, so at most
one command is going, and a cancel reaches it only through the thread of the
prompt that runs. A map of records would only repeat that; a record also keeps
a card of runs asking to be saved or skipped and an epoch for a conversation
left, neither of which ACP has (it has no card, and a `!cmd` is never saved into
the conversation), so each end is skipped as the card's Skip does and nothing
stays in the record. The editor's terminal path is the editor's: it runs the
command, so it races its wait against the cancel's signal (`cancel_watch`, the
one `/aside` waits on) and sends `terminal/kill`. On the fallback the stop
drops the `agent::commands::shell::run` future, which kills the shell and what it
started: the run is its own process group (`capabilities_core::process`, the
one the `bash` tool uses), so a `sleep 30; echo done` leaves no `sleep` behind,
and the 2-minute timeout kills the group alike, in the TUI and the app too. On
the editor's terminal the kill is followed by the release of the terminal; the
terminal keeps what it printed. Either way the call ends `failed` with the step
a stopped turn leaves behind (`agent::commands::shell::stopped`: `present::STEP_STOPPED`,
`└ Stopped before it finished`, titled with the time it ran), and the prompt
ends `StopReason::Cancelled`.

A cancel that finds the prompt running before its first step is not missed. A
prompt that has taken the lock still has work to start: the `Chat` (or
`Retry`) to send, the `!cmd` to start, the watch an `/aside` or the editor's
terminal waits on to take, the agent's slash op to send. Each of these is a
first step taken through the running prompt (`Running::begin_step`), under the
mutex that records it. A
cancel for the prompt's thread, under that same mutex, marks the running
prompt and then sends the agent's `Cancel`, stops the run in the record and
wakes the signal. So a cancel is either before a first step, which reads the
mark and ends the prompt `Cancelled` without taking it (no `Chat` sent, no
command run, no call shown, no model asked), or after it, and then the first
step has left what the cancel reaches: the `Chat` is on the agent's queue
ahead of the `Cancel`, the run is in the record, the watch exists before the
signal. The agent's queue has a place for each of the two reserved first
(`mpsc::Sender::reserve`, waited for outside the mutex) and sent under it, so
the order of the two on the queue is the order of the steps; and the `Cancel`
goes before the stop of a `!cmd`, so the next prompt, which the stopped
command lets in, cannot reach the agent ahead of the `Cancel`. The cancel
names the prompt it found by its place in the queue, so a prompt of the thread
that was sent after the cancel and runs by the time it has room is not marked.
Which work has a first step is named, not implied. A cancel stops, and a
cancel before it prevents: a `Chat` or a `Retry` (a `/retry`, a skill command's
turn, a command whose reply is a chat), a `!cmd` (the fallback's run, the
editor's terminal's wait), an `/aside`, and the commands the agent runs
through its slash seam (`AgentOp::Slash`: `/compact`, `/clear`, `/skills` and
the rest the agent lists), whose op is sent as a first step, so a `/compact`
or a `/clear` cancelled in the gap neither compacts nor clears; a cancel that
comes after the op was sent reaches a running compaction through the agent's
`Cancel`. A cancel does not stop, and does not prevent, the commands ACP
answers itself and that finish in a moment: the ones that only read (`/keys`,
`/settings`, `/capabilities`, `/copy`, `/exit`, `/logger`, `/mcp`,
`/provider`, `/telemetry`, `/websearch`) and the ones that set or change
something (`/mode`, `/effort`, `/thinking`, `/title`, `/profile`, `/model`,
and `/archive` and `/resume`, which archive, load or delete a saved session
and, for a delete, ask first). The editor's terminal that fails before it
shows falls back to the shell record; the fallback's start is a first step too,
so a cancel that came in while the terminal was being created, followed by a
terminal error, ends the prompt `Cancelled` with no call shown, where the
fallback once showed a stopped call.

Prompts are serialized on the prompt lock, so a prompt can wait behind another
thread's, and a `session/cancel` for its thread cancels it there. A prompt
joins the queue (`queue_prompt`) in the request handler, on the serial dispatch
loop and before the prompt's task is spawned (the task is polled only after
the next message, a `session/cancel` right behind the request, has been
handled), and leaves it when the wait ends, whichever way; a cancel marks every
prompt of the thread in the queue, and a cancel with nothing queued and nothing
running is not kept, so it never reaches a prompt sent after it. The prompt
waits for the lock or for the mark, whichever comes first: the mark ends it at
once, `Cancelled`, without waiting for the thread ahead of it, as an editor
expects. A mark that lands as the lock is won is read under the same mutex that
moves the prompt from the queue to running (`Waiting::start`), so from the
moment its request is handled a cancel finds the prompt waiting or running,
never neither; the prompt ends `Cancelled` there before anything runs. A
poisoned record is used as it is, never read as "nothing queued".
A cancelled prompt does nothing at all: no notice chunk, no model call, no
`!cmd`, no slash command. It does not take the boot's startup notices either,
which the next prompt to run shows, once. (A prompt cancelled after it started
has already shown them, which is once.)

## §9.7 Edit and diff

A successful `edit` or `write` whose result carries the file's text ends
with `ToolCallContent::Diff`: the path (made absolute against the thread's
working directory, as ACP asks), the old text (none for a new file) and the
new text (`present::file_change`). A `write` that replaced a file is
titled `Edit`, as its card asked; a new file stays `Create`. The editor
draws the diff and its counts itself, so the title carries no `+N −M`. A
result the sandbox cut short carries its summary instead, as the TUI then
draws a plain step row. On `session/load` the path is made absolute against
the folder the session was saved from (its record's `cwd`), else, when that
is not an absolute path, the load request's. A recorded turn's edit carries
no diff: the trace record keeps an edit's line counts, not the file before
and after (the app's Changes tab shows what a session wrote), so its end
carries the result's summary.

## §9.8 Assistant text

Answer text is held and sent as one `agent_message_chunk` when its segment
ends. A draft a capability rejects (`DraftRejected`) goes to the thought
stream as `↻ <capability> rejected this draft: <reason's first line>`
followed by the draft itself, never into the message. A rejection that names
`draft_solid_bytes` (the run stopped one stream of a reply it had continued
after the length limit, or asked again after: a nudged announcement, a
re-issued malformed call, a repair) takes back only that end of the held
text: what came before it stays held, because the reply it joins may still be
rejected whole, and goes out with the retry's text once that is settled. Text, thoughts and
notices are held in the order they came, and a rejection takes back the text
of every piece, whatever sits between them. On `Done` ACP sends
the turn footer (`present::work_footer`, the TUI's words: `6 steps · +3 −3 ·
24.8s · 6.1k in · 412 out`, what the turn's work came to as the reducer
counted it, then the time since the prompt started and the tokens; a turn
that ran no step says `5.4s · 1.8k in · 312 out`) as the turn's last thought
chunk, never into the message, so a copied answer carries no footer. The
editor folds the steps; the footer is where their count is said.

## §9.9 Notice

A command's result is an `agent_message_chunk` with its text (often a
markdown table). A compaction inside a turn (`Compacted`) is relayed as the
TUI's notice, `→ Compacted 42 messages → 6`, an agent message chunk: the
session layer compacts between `Done` and `TurnIdle`, or before `Done` when
a request would otherwise be refused "context full" (`in_turn`); before
that one, `Compacting` relays `→ Compacting the conversation to make room`
as a thought, since the result follows it. A pass that does not make room
ends the turn with the problem text, whose cause says it was tried (or that
the request is still too large). Mid-turn (before `Done`), both
notices, like every notice below, wait behind answer text that is held: a gate
may still reject it. A silent cut
(`PromptCut`) is relayed the same way, as `→ The server read 4k of 9.1k
tokens and dropped the rest; old tool output was shed to fit`, after the
answer text held back so far. A thinking cut-off (`ThinkingCut`) is relayed
the same way, and waits behind held text, blank lines around it, when the
reply goes on after it: `→ The model thought for 2.5k tokens, past its 2k limit;
turned thinking off for the rest of this turn` (or `lowered the effort to high
for the rest of this turn`); a thought stopped for repeating itself
(`ThinkingRepeat`) the same way: `→ The model's thinking began to repeat itself
after 1.2k tokens, about 300 of them the loop; asked again without thinking`.
Where the run told the model instead (there is nothing to lower: no level
below, no off switch, or the request already had it off), either notice ends `; stopped it and told
the model to act or answer` (`; stopped it and ended the turn` for the second told stop in a row, or the
third that lowered the reasoning, which ends the turn incomplete like any other, and `; stopped it and asked again` while the
run asks for its final report). A reply stopped for repeating itself
(`RepeatCut`) is relayed the same way: `→ The reply began to repeat itself; it
was stopped and about 600 tokens of the loop dropped`. The held text is cut
back to where the loop began, and the notice waits behind it, so a gate that
rejects the text still finds it to reject. `ContextUsage` (the context
gauge) is not sent: ACP has a message for it, `usage_update` (tokens in the
context and the window's size, stable in ACP v1 and in the pinned schema
crate), but lulu does not send it. A `/compact` between
turns says the same words in its own reply (`present::compacted`), so its
event, which reaches the next prompt before that turn's `Done` and is not
`in_turn`, is dropped. A command's error takes the problem shape
without keys: `✗ <message>`.

The boot's notices about keys and a project's config (the TUI's `→ ` notices of
§9.9: an ignored `api_key:` line, a saved key entered for another address, a
project's change of a provider's address that takes its key away, a project
setting that lulu ignores, an entry of the user's `projects:` that lulu skips,
the warning for an unrecognised `LULU_KEYRING` value, a `key_store` that is not `keyring` or `env`, or a config file that cannot be read as YAML, which keeps keys on the environment)
are one `agent_message_chunk` each, ahead of the first reply of the first prompt,
once per process: the second reply starts with its answer. The words are §9.9's
without the arrow, sanitised like any other untrusted text and never holding a key, a value from the
file or what a keyring entry holds. A keyring that does not answer within 15
seconds adds one: `The OS keyring did not answer within 15 s; keys come from the
environment this time.` A session whose sandbox is on and refuses every command (lulu run from a binary inside its own workspace) adds `The sandbox is on, but commands cannot run: <reason>. <fix> See /security.` (`agent::commands::sandbox::start_notice`), at every start. They never enter the transcript or a model request. A
model a project lists in `providers.<name>.models` stays in the model picker
even with no setting of its own.

## §9.10 Problem states

Each problem is one `agent_message_chunk` in the TUI's shape
(`present::TurnProblem::text`): glyph and title, the cause as a sentence, then
the way forward. The way forward names commands, never keys: the TUI's
`enter resume` reads `send a message to resume`, its `enter try again`
reads `/retry try again`.

| State | What ACP sends |
|---|---|
| Incomplete turn | The narration as a thought, then `▲ Stopped before finishing`, the cause, `send a message to resume · /retry start over · /model try another model` (a second stall: `▲ Stopped again before finishing`, no resume); `StopReason::MaxTokens` for a reply cut off at the length limit, else `EndTurn` |
| Error | `✗ The turn failed` (`✗ Lulu could not run the turn` from the session layer), the error, `/retry try again · /model change provider` (the session layer's: `/model change provider` alone); `StopReason::EndTurn` |
| Server out of memory | `✗ The server ran out of memory`, the server's own words, `/retry try again · /compact shrink the conversation · /model cap the context window`; `StopReason::EndTurn` |
| Stopped by you | No text; `StopReason::Cancelled` |
| Draft rejected | See §9.8 |
| Agent stopped | `✗ The agent stopped unexpectedly`, then ACP's own cause, `Restart the agent from your editor.` (the editor starts the agent), and no commands; `StopReason::EndTurn`. The same for a prompt or an agent command sent once it is gone |

## §9.11 Question card

An `ApprovalRequest` is a `session/request_permission` on the call's own id,
titled as its `tool_call`, with the card's choices in its words
(`agent::present`): `Allow once` (`allow`, allow once), `Allow <rule> for
this session` (`allow_session`, only when the call has a session rule) and
`Deny, and tell Lulu why` (`reject`). A call the gate judged risky carries
its findings as the request's content, one text line for each,
`<reason> · <target> · instead, <way out>` (`present::risk_row`; the target
and the way out where the finding has them), and has no `allow_session`, bar
a file call whose only finding is that it reaches beyond the workspace
(`Allow writes under /data/reports for this session`;
[approvals.md](approvals.md#beyond-the-workspace)).
Anything but an allow, a cancelled
request included, is a deny. A deny stops the turn, as the card's does:
ACP sends the deny, then `AgentOp::Cancel` (`AgentOp::answer_approval`,
the TUI's ops too), settles the call `failed` with the step's words and
`└ Denied by you` (`present::STEP_DENIED`; the stop can land before the
call's end, and a `ToolStart` or `ToolEnd` that still arrives for it changes
nothing), relays what the turn still sends up to its `TurnIdle`, and ends the prompt
`StopReason::Cancelled`, normally with no answer text (a turn that
finishes before the stop lands keeps its answer; the stray stop is a
no-op when idle). The
next prompt is the reason, and resumes the turn as the TUI's next message
does.

## §9.17 Aside

`/aside <question>` is answered by the same side agent as the TUI's
(`agent::aside`: a second, tool-less agent on the stateless path over the
thread's saved conversation, with the sanitizer ACP hands it), as one
`agent_message_chunk`: the TUI's notice, `→ Aside · <question>`
(`present::aside_notice`), a blank line, then the answer. A failure reads
`✗ <reason>` (no question: `Ask a question after /aside.`, the TUI's
words; no model selected; the conversation unreadable; the run failed). It
records nothing and never enters the session agent's op queue; the prompt
ends `EndTurn`. A `session/cancel` while it waits drops the answer and ends
the prompt `Cancelled` with no text, as the TUI's `esc` drops the card. ACP has no card: the editor shows the message
like any other, so it is the TUI's printed form (§9.17's `enter`). An
editor sends one prompt at a time, so an aside waits for a running turn
there, where the TUI's card answers during it.

## §10 Commands

ACP speaks the builtin table (`agent::commands::Builtin`): it advertises
every row but the terminal's own (`CommandScope::Tui`) and the one the terminal
and the app share (`/project`, `CommandScope::TuiAndApp`: an editor names the folders it works in itself), then the agent's
and the skills' commands, each name and alias once
(`merge_command_lists`). It runs them by variant (`commands/builtins.rs`),
under the canonical names with the aliases, as the TUI does:

| Command | What ACP does |
|---|---|
| `/mode [mode]` (`/permissions`) | Shows the thread's mode, or sets it for the thread and saves it as the default (`Saved as default: permission mode auto`), handing the agent the new config: a thread opened after starts in it, and an open thread that never chose keeps what it runs at (below) |
| `/thinking [on\|off]` | Whether the thread thinks, for the model's provider, by its configured name (`Saved as default: thinking off for Groq`); the effort level is kept while it is off. Only where the engine has an independent switch: elsewhere it says so (`present::THINKING_UNSUPPORTED`). |
| `/effort [level]` | The same for the reasoning effort of the model's provider, by its configured name (`Saved as default: effort high for Groq`); the levels are its protocol's, and a provider whose protocol is unresolved, or whose engine ignores an effort hint (`agent::EffortUnavailable::Unsupported`: oMLX, `mlx_lm`), has none (the `effort` config option is then not offered, and the command says `present::EFFORT_IGNORED`) |
| `/profile [name]` | The same for the convention profile |
| `/archive` | Puts the thread's saved conversation away and continues the thread in a new one, the editor's session id unchanged (`Archived <title>. This thread continues in a new session: ``<id>``.`); the archived conversation is kept, so the next prompt does not write over it. Its words are the TUI's (`agent::sessions::archive_current`): `Nothing is saved yet to archive; send a message first, then archive the session.` before the first turn is saved ([sessions.md](sessions.md)) |
| `/resume` (`/session`, `/sessions`) | `list` (or nothing) lists the saved sessions, archived ones left out, the pinned ones first in the order they were pinned (a `State` column marks them `pinned`; it appears when one is pinned), and `session/list` does too, pinned sessions first (an editor reopening the thread of a conversation archived under that id, `session/load`, restores it and is told), and to an editor that names its folder it sends that workspace's sessions, those of its worktrees (`<folder>/.lulu/worktrees/<name>`) with them, its own pins first, however many newer sessions other folders have (`agent::sessions::pinned_first_in`, as the app's sidebar lists a workspace); `--archived` (or `list --archived`) lists the archived ones alone, marked `archived`; editors show the pins but have no pin command: sessions are pinned in the desktop app (the sidebar's row menu and the palette); `load <id>` (or the id alone) loads one (``Session loaded: `<id>`. The steps of earlier turns are not shown here.``, then `Restored <title>` for an archived one); `delete <id>` asks first (below), then leaves the worktree the session ran in (if it ran in one of its own) by `agent::worktree`'s one rule, as the terminal does: a clean worktree is removed without a word and its branch kept; one with uncommitted files asks the editor `Delete the worktree of <id>?` (`present::worktree_delete_question`, a `Delete` permission request whose content is the uncommitted files, `present::worktree_uncommitted`, with `Remove` and `Keep`), `Remove` removes it (`Removed the worktree; <branch> is kept.`), `Keep` or a cancel leaves it and says nothing; a worktree another saved session, an open thread or the agent's workspace folders work in stays and says so; what is said follows `Session deleted: …` as its own paragraph. `/archive` leaves a worktree alone |
| `/title <words>` | Names the thread's saved conversation (`Session titled: <name>`, the TUI's words from `agent::sessions::title::set`); `✗ Usage: /title <words>, or /title --clear for the first message` with none (`--clear` takes the name back), `✗ Nothing is saved yet to title; send a message first, then name the session.` before the first turn is saved. `/resume` lists the name |
| `/settings` | The thread's settings as a table: model, permission mode, reasoning (`Thinking: on · Effort: low`, `Thinking: off`, or `Effort: low` where the engine has no switch: `present::reasoning`; no row for a provider with no effort levels), profile; then the model's engine and limits in the words `/model` and `/status` use (`present::model_fact_rows`), then what each part of a request may take (`Reply room`, `Thinking allowance`, `Tool result cap`), before the model's training maximum (`N tokens, named by the engine`, where the engine names one) and the engine's own window setting |
| `/keys` (`/help`) | Lists the commands by section: an editor has no lulu keys |
| `/provider` (`/providers`) | The configured providers as a table (name, protocol, endpoint, engine, `API key set` / `API key from $GROQ_KEY` (the variable a provider's `api_key_env` names, while it is set) / `no API key` / `keyring unavailable` / `key not used (project config)` (also `… entered for another address`, `… unreadable`, `… written by a newer lulu`: a key lulu holds and will not use); a key is never printed), read-only: an editor has no sheet, so adding, editing or removing a provider is the TUI's Providers tab or the Lulu home's `config.yaml` (`present::provider_summaries` is shared) |
| `/model [provider:id]` | Shows the models grouped under each provider's name (`### Groq`, then `- \`Groq:llama-3.3-70b\``), or switches; `provider` is a configured provider's name and may contain spaces (`Work OpenAI:gpt-5.5`) |
| `/skills new <name> [--project]`, `remove`, `trust`, `untrust`, `on`, `off <name>`, `folder add`, `remove`, `on`, `off <path>` | Answered by ACP itself through the skills capability's one flow (`capability_skills::ops::run`), in the agent's own workspace folders, as the TUI and the app do: a change is saved to the config and the agent rebuilt from it, and the reply is the capability's words (`Skill review is off: …`, `Created skill review at <path>; edit its SKILL.md.`). `remove` of a skill in lulu's own folders asks first with a `Delete` permission request (`Remove`, `Keep`); Keep or a cancel answers `Kept skill <name>.`, and a skill in another agent's folder is refused before any question. The folder forms (`folder add`, `remove`, `on`, `off <path>`) only write the config and ask nothing: they answer `Reading skills from tools in each workspace: its skills ask before they load.`, `Skills folder tools is off: its skills are not read.` and the like, and a path that is no folder, a folder already listed, or one that cannot be switched or removed (a convention's is turned off, lulu's own and a plugin's are not the user's) is refused in words with no rebuild. `/skills` alone, or with other text, goes on to the session layer (the row below) |
| `/plugins`, `/plugins <text>`, `reload`, `on`, `off`, `trust`, `untrust`, `remove <name>` | Answered by ACP itself through the plugins capability, as the TUI and the app do. The forms go through its one flow (`capability_plugins::ops::run`): a change is saved to the config and the agent rebuilt from it, so the plugin's hooks, skills and servers follow, and the reply is the capability's words. `remove` asks first with a `Delete` and a `Keep` option. `/plugins` and `/plugins <text>` reply with the rows the sheets draw (`capability_plugins::sheet::entries`, as text by `input::sheet::listing`): a heading per plugin, its state in the skills sheet's words with its folder, its skills and servers by count, and a line per hook (matcher, timeout or `async`, the last check) and per refused entry, and the note of each key its servers are owed (`key missing: Tavily API key`, `agent::server_keys`); `text` keeps the plugins whose name holds it |
| `/status`, `/context`, `/clear`, `/compact`, `/skills list`, `/skills reload` | Run by the session layer (`AgentOp::Slash`), their text as the reply (`/status`'s `Limits` and `/context`'s `Plan` table carry the plan rows: `Reply room`, `Thinking allowance`, `Tool result cap`); `/status` has a `changed files` row (`none`, or `2 (1 modified, 1 added)`: the files this session's tools wrote, [sessions.md](sessions.md)), a `keyring` row (`available`, or `unavailable (keys come from the environment)`), a `keyring service` row (the service the keys live in: `lulu-coding-agent:<path of the home>`, or `none (keys are not kept in the OS keyring)` with `LULU_KEYRING=memory` or `key_store: env`; the `keyring` row says `off (key_store: env; keys come from the environment)` where the keyring is off by choice) and a `home` row (the Lulu home: `~/.lulu`, or the folder `--home` / `LULU_HOME` names; `~/…` under the real home) |
| `/retry` | Runs the thread's last question again, as a turn |
| `/aside <question>` | The side agent's answer (§9.17) |
| `/security` | The Security page as Markdown (`agent::commands::security::Page::to_markdown`): a `# Security` heading and `## Sandbox`, `## Permission mode`, `## Guards`, `## Protected places` and `## Keys`, each a note and a table of Field and Value; `/security keys keyring` and `/security keys env` save where provider keys are kept (`key_store`, the user's own config; it applies at the next start, so the reply says so and the Keys table marks the saved choice `(saved)` and, while it differs, what is `In force now`); a save that fails (a config file that does not parse is never written over) is answered `✗ Could not save where provider keys are kept: …. Nothing was changed.`, with the choice not applied; any other argument gets `Usage: /security [keys keyring|env]`. Listed under the Capabilities section of the command list |
| `/capabilities`, `/logger`, `/telemetry`, `/mcp`, `/copy`, `/exit` | Their settings as a table, or what to do in the editor |
| (config options) | A key an MCP server is owed (a plugin's or a configured server's) is the config option `key:mcp:<server>:<VARIABLE>` (the id keeps the server's id, the account; its name says the key and the server as the transcript and `/status` do, `Exa API key (lulu-exa)`: a plugin's main server by the plugin's name, another by `<plugin>/<server>`, `agent::settings::mcp_config::server_name`): a select whose current value is `set` or `missing` (named in `/status`'s words), with `check` (read the keyring again) and, for a kept key, `forget` (clears it through `KeyBook::edit`); its description says to set the key in a terminal with `lulu keys set "<account>"`; where the keyring is off by choice (`key_store: env`) the key is read from lulu's environment and the select has the one choice, `From $VAR · set` or `From $VAR · not set — export it before starting lulu` (`$VAR` the variable of the key's own name, or the one `secret_env` maps it to), with no `check` and no `forget`, and a description that says to export the variable before lulu starts; a **plugin's** key that the user has not allowed has, beside that, the choice `use` (`Use $VAR`), which writes the mapping to the user's own config (the one act that lets lulu read the key from its environment), and an allowed one the choice `stop` (`Stop using $VAR`), and its first choice reads `Not read until you allow it: Use $VAR`. It never takes the key: any other value is refused with nothing written (`Nothing was saved: lulu takes no key through the editor. …`), because a value sent through the editor sits in its protocol log and its own state, and in lulu's log at trace level, before lulu could refuse it, and a picker has no box to type one in. It applies mid-turn; the keyring is read when a thread opens or loads, on `check`, and on `/plugins`, each within 2 s ([plugins.md](plugins.md#where-a-person-sets-a-key)) |
| `/websearch [name]` | The web search choices as a table (on or off, the plugin in use, then each plugin that declares a `web_search` alias and where its claim stands, `agent::settings::capability_rows::web_search_members`), with `Lulu has no web search of its own.` and the `lulu plugin add` line when none does (or that the config switches web search off here, `agent::settings::capability_rows::web_search_notice`); with a name, chooses it through the TUI's flow (`agent::settings::capability_rows::web_search_ask`): saved as the default and the agent rebuilt (`Web search uses lulu-tavily from the next turn.`; an unknown name or a plugin that cannot serve is a failure that says why) |
| `/sandbox`, `/sandbox on`, `off`, `network on\|off`, `secrets on\|off`, `processes on\|off` | Answered by ACP itself in `agent::commands::sandbox`'s words: the bare command prints the Security page (below) and the usage; the page's Sandbox group says what is in force (`In force: on (Seatbelt) · network on · credentials hidden · signals any process.`; on but refusing every command, `In force: on (Seatbelt), but commands cannot run: <a few words>` and a first `Commands cannot run` row with the reason and the fix), a form waits for a turn in flight, then saves the switch to the config as the default (global: each session's next turn; another lulu running takes it when it starts again) and the agent is rebuilt from it. While `sandbox` is off the page's table ends the value of `Network`, `Hide credentials`, `Signal other processes` and `Also writable` with `(applies when Sandbox is on)` (they are saved and change nothing until it is on), and the reply to `/sandbox network off` and its kin is `Sandbox network off. Applies when Sandbox is on.` No config option: the sandbox is not a session setting ([sandbox.md](sandbox.md)) |

`/expand` is terminal-only and never advertised.

ACP changes no capability setting but the sandbox's (`/sandbox`, above) and
which plugin serves web search (`/websearch <name>`): `/capabilities` lists
the settings, and the editor has no sheet to type one into, so there is no
input to refuse. A command that sets one would go through
`agent::settings::capability_rows::set_setting`, which keeps the stored value on input a
setting refuses and returns the words to send (the setting's label and why it refused); empty input for a number or a switch would clear it, back
to the default. The TUI and the app use that rule today
([tui.md](tui.md) §9.12).

The words a setting's notice says come from `agent::present` (`SessionSetting`,
`saved_as_default`), and so does the error for a value
`/mode`, `/effort`, `/thinking` or `/profile` does not know (`present::unknown_setting`,
the TUI's). Every destructive action asks:
`/resume delete <id>` sends `session/request_permission` titled `Delete
session <id>?` (`present::delete_session`, the TUI's confirmation) with the
options `Delete` (`delete`) and `Keep` (`keep`), ACP's own words for the
TUI's `enter delete · esc keep`; only `Delete` deletes, and `Keep` or a
cancel says nothing. The question's call is then settled, `completed` on
`Delete` and `failed` otherwise, so the editor's entry does not stay
pending. A profile's notice ends with what it reads
(`present::profile_reads`), as the TUI's does. A saved default goes to the
user's `~/.lulu/config.yaml` (the path `lulu acp` hands the server: the folder
`--home` or `LULU_HOME` names for an editor that launches `lulu acp` in a
sandbox) and
waits out a model switch in flight.

Every change of a mode, effort, thinking or profile is saved as the default,
from a command, the mode selector (`session/set_mode`) or a config option
(`session/set_config_option`) alike: the thread switches at once, then the
save hands the agent the new config, so a thread opened after starts with it.
An open thread that never chose that setting keeps what it runs at: the agent
records the old value in each such session and says so
(`SessionSettingKept`, with the provider for an effort or a thinking switch),
and the event router mirrors it apart from the thread's own choices
(`session_settings.rs`). A boundary (`/session load`, `/clear`, a reset)
drops it: the agent's `SessionReset` for the conversation follows every event
it sent before the boundary, so a kept value routed late never outlives it.

Thinking and effort in an editor: the `effort` config option lists the levels lulu can back for the
model (`agent::effort_levels_for`: its list's where it published some, else the
ones the person declared under the provider) (its description says it is used while thinking is on, where
there is a `thinking` option), and a `thinking` option (id `thinking`, values
`on` and `off`) is listed **before** it, only where the engine has an
independent switch recorded (`ModelFacts::has_thinking_switch`). Every choice's name starts with a capital, as the TUI's status row (in the input box) and the app's tray say it: the modes are `Manual`, `Auto` and `Bypass` (`Mode::title`, in the mode selector and the `mode` option alike), thinking is `On` or `Off`, an effort level `Low`, `High` (`present::text::label`), a profile its title (`Agents`); the values on the wire stay the lowercase ids. No `effort` option is listed where lulu can back none: the engine ignores an effort hint, the model's list says it takes none, or lulu cannot tell which levels it takes (`/effort` and a stale request then say which, `present::EFFORT_IGNORED`, `present::EFFORT_UNKNOWN`). Both apply
mid-turn, and are saved as the default, like `mode` and `profile` (no prompt lock);
the options are static, so effort stays listed while thinking is off and its
stored level applies again when thinking is on (`/effort <level>` while off
says `; it applies when thinking is on`, `present::applies_when_thinking_is_on`).
Setting `thinking` where the engine has no switch is an `invalid_params` error
with `present::THINKING_UNSUPPORTED`. An engine that is detected in the
background has no switch until detection lands. The agent then reports it (a
gauge refresh, `ContextUsage`, which the event router sees outside a turn
too), and the router sends the active thread a `config_option_update` with the
new list. It compares the ids of the options with those last sent
(`AcpState::options_for_client` keeps them for every list the editor gets) and
sends nothing when they are the same, so a refresh that changes nothing is
silent.

Providers in an editor: the `model` config option lists the models of EVERY
configured provider (the config's own `models:` and what each provider's
endpoint lists live: one that has a key, or a `base_url` that may be keyless;
one that cannot be reached keeps the others), each choice valued
`provider:id` (the provider's name as the user gave it, spaces included, parsed
back once at `set_config_option`) and labelled `provider · id`. Choosing one
switches the model and saves it as the default, never a key. Editing providers
is not an editor's job (§10's `/provider` is a read-only table).
