# Frontends and their test harnesses

## Every frontend shows a turn the same way

There are four frontends: the TUI (`clients/cli`), ACP (`clients/acp`),
one-shot mode (`lulu -1`, in `clients/cli`) and the app (`clients/app`). They do
not each apply the rules of a turn: they all feed the same `AgentEvent`s to one
reducer, `agent::turn::Transcript` (`sdk/agent/src/turn`), and draw or send
what it holds. A block (`agent::turn::Block`) has no colour, glyph, width or
key in it, and the words it says come from `agent::present`. The reducer is
the one place a turn's rules live: a client never decides one of its own, and
a rule it wants changed is changed there (below).

**The rules live once, in the reducer, with their tests there:**

- A turn is a unit: `begin(message)` opens one, `finish` closes it, and
  `Transcript::turns()` groups the blocks under it with what a done turn says
  of itself (the answer's first sentence, or the problem's title when it ended
  in one; its steps, `+A −D` and time) and where its work ends and its answer
  begins (`TurnView::work_blocks`, `work_end`: everything between your message and
  the answer, the thoughts, steps and narration up to its last step and the
  thoughts and rejected drafts right after it, then the answer; both stop
  where the turn ended, `body`,
  so a `!cmd` printed after it is neither work nor one of its steps). The TUI, ACP and one-shot read the flat
  stream of blocks as a turn runs; the app reads the turns, and so does the
  TUI where it needs one whole (`/copy`, a loaded session's turns,
  `Transcript::turn_view`).
- What a turn's work came to is said in one set of words,
  `present::WorkFacts` (`TurnView::work_facts`: `3 steps · +4 −2 · 8.1s`,
  each fact only when there is one, nothing for a saved turn that kept
  none), and whether a finished turn's work folds to one row is one rule,
  `turn::folds_work`: the turn is done, its work is `WORK_FOLDS_AT` (3) rows
  or more, and it is not the last turn while that ended in a problem. How
  many rows a block takes is how a frontend draws it, so each counts its own
  rows and asks the rule; none keeps a copy of it.
- What the conversation is doing as a whole is `Transcript::activity`: idle,
  working, waiting on a question, or stopped (by you, or failed). A cancel is
  never a failure, and a client that shows the state outside the transcript
  reads it there. What such a sign shows for it (off, working, waiting,
  failed) and how long a failure shows (5 s from when it is first seen, never
  twice for the same one) is `agent::turn::Signaller`: the TUI's progress bar
  and the app's running line over its content read the same rule and keep only
  their drawing.
- A rejected draft (`DraftRejected`) is never the answer. Its text becomes one
  `RejectedDraft` block. How far it reaches is decided by counting the answer
  text streamed since the last tool call (the event says so), never by which
  blocks a client happened to take: a settled step, a thought, a notice or a
  row between the pieces is passed over, and only a block that closes part of
  a turn (the message, the footer, a problem) stops it. With
  `draft_solid_bytes` only the end of that text is the draft; a rejection of
  the whole reply takes the earlier part too. The reply is only
  what the run keeps. `/copy` and `/copy N` read the same answers
  (`Transcript::answer_back`), one for each turn that has one
  (`TurnView::answer`, the text after its last step): a turn of steps
  alone, one whose only words were narration before a step and one that
  stopped short have none and are passed over by both. The last answer is
  copied as the reply kept it, whole across a continuation, a thought or a
  notice. A repeating reply is cut by the bytes the event names
  when all of its text is still waiting, by non-whitespace bytes when a client
  took (and trimmed) part of it.
- A note a capability adds under the accepted answer (`finish_note`,
  grounding's coverage footer: the files read in full and in part, the
  searches `| head` cut, and the claims the tools did not back) is answer text: it streams as one more
  text delta after the last request has ended and extends the answer's block,
  so no client draws or saves it differently (`text_after_the_last_request_extends_the_answer`).
- An incomplete turn's words are narration, not the answer: the same count
  (`take_narration`) finds them, the problem block stands in their place, the
  reply is empty, and `enter` resumes the turn unless that was the second
  strike.
  A turn that ran out of steps or kept sending refused calls is incomplete
  too (`iteration_cap`, `repeat_loop`): the model's report of what it found
  is the turn's last text and is stored before the marker, so it is shown as
  narration and the next message resumes the turn.
- A step that never gets its own end is settled once, in start order, with the
  words for it: denied by you, stopped before it finished, ended without a
  result. A call announced by its permission request counts from the request
  and settles among the started ones. A start or an end that arrives for a
  settled call changes nothing. A turn never ends with a step running:
  `finish` settles it as stopped (a `TurnIdle` before `Done`, or one that ends a
  permission wait).
- When the agent goes away mid-turn (no terminal event) the steps stop and the
  agent being gone is the problem. ACP, which holds the answer back until it
  is judged, sends none of it, nor the thoughts and notices behind it
  (`Transcript::abandon`); one-shot prints the answer text it holds, as it
  does before an error, then fails with the problem; the TUI keeps what it
  already shows.
- A failed run offers to try again; a session-layer failure and a turn you
  stopped offer nothing. A stop closes the turn with how long it ran.
- Three or more settled reads (or searches) in a row fold into one block.
- The live line's word is the last event that proves it (`Phase`); nothing is
  guessed from timing or counts.
- The footer is token counts and time, present only when there is something to
  say, and what the turn's work came to (`Block::Stats::work`, a `Tally` of
  its steps and the lines its edits changed, counted as each step settles,
  so ACP, which keeps no blocks, has it too; a turn read back from its
  record counts its own blocks again): the TUI and ACP say it in the footer
  (`present::work_footer`), the app in its work row, so its footer leaves it
  out; notices (a compaction, a cut, a repeating reply) are blocks in order
  with the text around them.
- A turn's trace is `Transcript::trace` (`agent::turn::trace`): the same turn
  as typed nodes (your message, each request to the model, the calls its reply
  made, a wait on you, the end), each with when it began from the turn's
  start, how long it took and the cell it sits in, and the edges between
  them. The reducer learns where a request begins and ends from
  `RequestStart`, which the run sends just before the request's stream (and
  its `gen_ai.call` span) opens, and `RequestEnd`, which it sends once the
  stream has ended and the request's usage is settled, after its
  `ContextUsage`, saying whether the request was answered, failed or stopped
  by the run. It learns that a question was answered from `Prompt::settle`
  (`Transcript::answered`; ACP, which answers without a `Prompt`, says it
  too): the time between the question and the answer is a wait of its own,
  never the call's. `RequestStart` also says what the request was sent
  (`agent::sent`): the reducer keeps every distinct system prompt, tool and
  block once, by its version, to a bound in bytes (`trace::KEPT_BYTES`; what
  went first is said to be `not kept`, never shown as another), each request
  by the versions it was sent, and a Prompt node where they differ from the
  request before (`Transcript::prompt_page` reads its views and its diff,
  `Transcript::sent_with` and `sent_tail` a request's part). Every
  reducer holds that store, the TUI's, ACP's and each open app session's
  alike, up to its bound, though only the app draws it: accepted, so each
  holds the same trace. The store starts over with the conversation
  (`Transcript::clear`, and a saved session put in by `replay_saved` or
  `replay_recorded`, which keep the versions a recorded turn's pages read),
  as the run's record of what it sent does. Every frontend's reducer applies
  the two events, so each holds the same trace. Its
  layout is decided here too: rows run down in time, your message, each
  request (with what it was sent just before it, where that changed) and
  the end sit on the spine, one reply's calls share a row and
  fold past five, and a request's thoughts and text ride inside it. A saved
  turn read back from the session's record is the turn as it ran; one with
  no record is your message and the answer, marked saved. So are the words a
  drawing says (`TraceTurn::title`, the frame's `Turn 2 · 18.4s · 41k → 1.1k`,
  and `TraceTurn::words`, a node's type, title, qualifier and time, and
  `NodeStatus::words`); one turn reads alone (`Transcript::trace_turn_at`),
  so a drawing keeps the turns that ended and reads again the one that
  runs. A turn in one line, without its nodes, is `Transcript::turn_summary`:
  where it stands (`TurnStanding`: quiet, running, waiting on you, failed, with
  its `words`), its frame's title and the first line of your message. Every
  place a reader can land on is one sequence, the walk (`Trace::walk`,
  `TraceTurn::walk`): your message, a Prompt node before its request, each
  request and the thoughts and drafts inside it, a reply's calls left to right with a wait just before the call
  it held, a fold and then each call it holds, a nudge where it is drawn,
  the asides of a row, the end, then what happened after it;
  each stop says the node drawn for it (`TraceTurn::drawn_as`) and what the
  detail view opens for it (`Opens`), and where it is in words
  (`stop_place`, `7 of 27 · turn 2`).
  Lulu's own messages to the model are nodes (`Nudged`, by its `NudgeKind`,
  with the text the model was sent), between the request that prompted them
  and the next; so are a model switch and a rebuild's tools (`ModelChanged`,
  `ToolsChanged`), a setting (`SessionSettingChanged`, with what it was, and
  `SessionSettingKept`, for the session the frontend says the reducer
  follows, `Transcript::follow`, and for its model's provider), a request shed
  to fit (`Shed`) and a compaction's summary call (`Compacted`'s `summary`).
  What comes with no turn open is kept with the turn before it, after its
  end, or above the first turn's message; what has no place is counted by
  kind (`trace::Unplaced`) in one aside a turn. A call is known by its turn,
  its id and how many of the turn's calls had that id before it
  (`trace::CallRef`; `trace::steps_of` names a turn's steps so), never by
  its id alone; the model and ACP are sent the id alone. A call a hook
  rewrote keeps what the model sent beside what ran, both redacted. Your own
  `!cmd` is a node once the frontend that ran it says so
  (`Transcript::ran_locally`, with the step `commands::shell::Runs` gave an id of its
  own), and so is a run the window starts between turns through its events
  (a revert, a commit) and says is its own (`Transcript::window_run`); a
  call's start with no turn open that no frontend said is its own is
  counted, never taken for yours. The app
  draws the trace as its Trace view ([app.md](app.md) §16) and the summaries
  as its turn rail, on either view (§7); the TUI and ACP do not
  ([the trace of a conversation](#the-trace-of-a-conversation)).

**A change to a turn's rules is one pull request in the reducer, with its test
there, plus a drawing test per client**: what the TUI draws for the new block
(a golden or a render test), what ACP sends for it (`protocol_tests.rs`), what
one-shot prints for it, what the app draws. The clients' own tests stay about
drawing and wire format; none re-tests a rule.

How each client takes the blocks is its own, and is not a rule:

- the TUI prints blocks as they settle (`pending_blocks`), peels the streaming
  text a paragraph at a time, holds a run of reads to fold it, and reflows when
  a rejection reaches text it printed (`Applied::reprint`);
- ACP and one-shot cannot take a message back, so they hold the answer until
  its segment ends (`Transcript::release`, `take_final`): the draft goes to the
  thought stream (ACP) or is dropped with a notice on stderr (one-shot), and
  the narration of an incomplete turn likewise (`take_narration`);
- the app draws `Transcript::turns()`, folding a run of reads at the places
  `steps::fold_spans` gives (the rule `steps::fold_runs` applies to a whole
  turn). `turns()` is for a client that keeps what it takes (`mark_taken`);
  one that takes blocks away for good reads the stream;
- the TUI and the app draw the same diff under an edit: `agent::turn::diff`
  holds its rows, its hunk headers and the definition they name, its fold and
  the words that changed; each frontend colours and lays it out;
- the TUI and the app share the detail view's behaviour: `agent::turn::detail`
  holds which steps exist, what a step opens on (`Content`), the search
  (`Search`, `occurrences`) and the text `y` copies; each frontend draws the
  content and searches the rows it draws. A `wait` or a `stop` has no
  arguments, so what ties it to the job it is about, and to the `bash` step
  that started it, is read once, in `agent::turn::job` (`links`, over every
  step of the conversation): the detail view opens such a step on its job's
  command (`detail::content_in`), the app also draws the link and a
  `background` tag, the TUI neither. The TUI steps through the steps
  (`step N of M`); the app's pane walks the trace's stops (the walk above),
  pages and steps alike.

## What a client builds on, and does not own

What two frontends would otherwise each write lives in `sdk/agent`, so a
client keeps only how a thing looks and which key reaches it. The TUI and the
app call all of it, and the TUI's goldens did not change when each part moved
down, which is the proof it moved rather than changed.
[architecture.md](architecture.md) lists the modules; the behaviour is:

- **The turn** (`agent::turn`): the reducer above, the diff model under an edit
  (`turn::diff`) and the detail view's behaviour (`turn::detail`).
- **Typed text** (`agent::typed`, `agent::paste`, `agent::field`,
  `agent::choices`): which characters of a line are a command, a path, an
  image chip or a held paste; what a long paste is swapped for when sent; the
  messages sent that `↑` and `↓` walk, with the attachments each brings back
  (`input::typed::SentHistory`: a repeat of the newest is kept once, the last 2,000
  are kept, and an entry's attachments are found by its exact text; both
  composers walk it); a
  one-line field edited around its caret (a sheet's filter and field editor,
  the detail view's search); the list inside a sheet, how its filter matches
  and where its focus rests and moves (`agent::input::sheet::List`, behind each
  client's own row type; the TUI's sheet and the app's popovers each hold
  one); the effort groups and their
  locked rows; `agent::commands::fuzzy`, the palette's matching;
  `agent::file_picker`, the `@` picker's files, rows, mention and the state that opens, narrows and closes it.
- **Providers, keys and settings** (`agent::provider_ops`, `provider_form`,
  `model_ops`, `config_writer`, `boot_keys`, `capability_rows`, `mcp_config`,
  `settings_fields`, `commands::plan`, `commands::security`): creating, renaming, re-pointing and
  deleting a provider, a key saved off the event loop and bound to an address,
  the form's fields and their words, the model lists, the writer of the user's
  config. A frontend gets an `Effect` back and carries it out.
- **The sheets of `/status` and `/skills`** (`StatusReport::groups` and its
  notes, `agent::present` for `/clear` and `/copy`, `capability_skills::sheet`):
  the report's groups in their order, the words a clear and a copy say, and the
  Skills rows with the change each writes (trust, a switch, a folder added or chosen,
  switched or removed, and the sentence that asks before a folder is
  forgotten). A client draws them.
- **The registry** (`lulu_sdk::capabilities::registry`): the capabilities in the
  one order every frontend registers them.
- **The question, the shell, the aside and the esc ladder** (`agent::question`,
  `agent::shell`, `agent::aside`, `agent::ladder`): the choices of an approval
  and what a deny settles (`Prompt::settle`); a `!cmd` run, whether its output
  is saved or skipped and the parts that go with the next message; the side
  question and its card; and the order `esc`, and `enter` on an empty composer,
  take. A client draws the card and binds the keys.
- **Words** (`agent::present`, `agent::text`): every sentence, title, footer and
  notice a client says. Where an action has a name of its own in each
  frontend (a key in the terminal, a link beside the words in the app), the
  sentence is written once and `present::ActionWords` says the action or the
  place: the model list and the key lines (`KeyNotUsed::line`,
  `ActionWords::no_api_key`) take the frontend that asks, the TUI's `ctrl+e` and
  the app's nothing but `Update lulu first.`, since its `fix in Providers` row
  is the action; `model_place` names the TUI's tab or
  the app's popover and Settings section, and the delete-provider note takes it. A slash command that does the same in both
  (`/provider`, which enters a key) is the one word in the notices; `/model` is
  not, so no notice sends someone there for a key.

A change to any of these is a change in the SDK with its test there, and the
clients' goldens or references stay as they are unless what is drawn changes.

### The record of a session's writes

The io capability records every file a session's `write` and `edit` changed,
with the content the session first saw ([sessions.md](sessions.md), "The
working set"). A frontend reaches it by ops, never by reading the file system:
`AgentOp::WorkingSet` and `FileSides`, and `RevertChange` and `RunShell`, which
are gated as a write and a `bash` call and fail safe. Where it is shown:

- the TUI, the app, ACP and one-shot say it in `/status`, as a `changed files`
  row (`none`, or `3 (2 modified, 1 added)`), counted from the record alone
  (the app's is a popover of the report's rows, `StatusReport::groups`);
- the app also shows it, in the last turn's
  footer, which shows `N files changed`, and the review pane's Changes tab lists the
  files, with the diff against what the session first saw, Revert and Commit.
  Both come from `AgentOp::WorkingSet`, which reads the disk: how many recorded
  files differ from their base now. The app reads it once and then keeps the
  list by `AgentEvent::WorkingSetChanged` (`AgentOp::WatchChanges`), not by
  asking again after every turn; the record hears only of its tools' writes, so
  a turn that ran `bash` (which can change a recorded file: `git checkout`, a
  formatter) is followed by one more read. `/status` counts the record alone, with no
  file read, so the two can differ once `bash` or an editor has touched a
  recorded file.

Revert, Commit and the Changes tab are the app's alone: only a window has a
place to show a diff and ask. Asked during a model turn, a revert or a commit
is held by the window and starts when the turn has ended, ahead of the
messages written after it, as a step of its own after the turn's (the step the
window adds when one starts would otherwise join the turn it is added in and be
settled as failed by that turn's end); a held commit is checked against what
the person reviewed first ([app.md](app.md) §14). A `bash` run that writes files, and a change made
outside the session's tools, are not in the record, in any frontend.

### A saved session is shown from its record

The transcript holds each turn as your message and the answer; what a turn did
is the session's record beside it ([sessions.md](sessions.md), "What a turn
did is kept beside the transcript"). The SDK writes it for every frontend: the
session layer folds every event it sends into a reducer of its own for the
session (`EventSink`, a `Recorder` running the same `Transcript`), an
approval's answer settles it as a frontend's does
(`Transcript::answer_question`, which `input::question::Prompt::settle` uses), and a
saved turn's line is written through the memory capability before its
`TurnIdle` goes out. The events reach a frontend in the same order and at the
same time, except `TurnIdle` (and a change between turns, written as it
happens), which waits for the line, never longer than two seconds. Your own `!cmd` and the window's own runs never reach the session
layer, so they are not in it.

One reader opens a saved transcript for every frontend: `agent::turn::saved_turn`
reads its messages into turns (`saved::turns`), and takes a user message apart
(`saved::said`) into the words typed, the images that went with them and the
`!cmd` runs saved into it (`commands::shell::SavedRun`, read back from the text part each
was sent as, `ShellRun::for_model`). A saved run is no part of what you said: live,
the app prints its step after the turn before it and above the message, and ACP
sends it as a call of its own, so a replay shows each the same way
(`SavedRun::block` is the step). The runs are numbered over the transcript, so
each step has an id of its own (`commands::shell::saved_call_id`), as a live run's does:
the trace and the detail view never take one run for another. A frontend never
joins a message's text parts itself.

No frontend draws a turn from the journal or from spilled output. The app
reads the record back through the reducer: a turn matched to its line by its
run is `Transcript::replay_recorded`, in the state a live turn ends in, its
pages saying what the record did not keep; a turn with no readable line is
`Transcript::replay_saved` (`TurnView::saved`), and over each run of those
the app says `present::UNRECORDED` once. The TUI reads a loaded session
back the same way (`/resume`, and `--session` at startup) and prints its last
turns already folded by the same rule and in the same words as the app's
work row (`folds_work`, `WorkFacts`; `tui.md` §9.4, Resume), with
`present::UNRECORDED` over each run of turns with no record and
`present::earlier_turns` for the turns it leaves unprinted. ACP's
`session/load` reads each turn back the same way and sends a recorded turn's
blocks through the mapping a live turn's go through (`acp.md` §9.4): its
steps as tool calls in their places, then the answer and the footer, with
`present::UNRECORDED` over each run of turns with no record. The three share
the rule `Transcript::replay_turn` (the record, else the words); how each
shows a saved `!cmd` run before the message is its own. `/resume load` in an
editor replays nothing and says so (`present::SAVED_KEEPS`).
One-shot prints no turns of a session it continues. A change here is a change in the SDK and one drawing test per
frontend, as for any turn.

## The trace of a conversation

The trace is the conversation as what ran: each turn as typed nodes joined by
edges, with when each began and how long it took, laid out in cells a frontend
turns into points. It is the turn reducer's second read
(`Transcript::trace()`, `trace_at` on a given clock, `trace_turn_at` for one
turn), so its rules are written once, in `agent::turn::trace`, and any
frontend could draw it. The app draws it ([app.md](app.md) §16); the TUI and
ACP do not. The trace is not read from the telemetry spans: it has their shape
(turn, request, call) and is fed from the same places in the run, but it is
typed and per session, where a span's name and fields are strings on a
process-wide subscriber, and telemetry picks no location, so it could keep
nothing beside a session. Telemetry is the way to send a run out; the trace is
the way to look at it here.

```text
Trace
 └─ TraceTurn        n, began (wall clock), elapsed, tokens, how it ended
     ├─ TraceNode    id, kind, label, began_ms (from the turn's start),
     │               elapsed_ms, status, request (which model call it belongs
     │               to), cell (row and lane in the turn), inside, step
     └─ TraceEdge    from, to, kind (Call, Result, Next)
```

`NodeKind` is an enum, and a node's type, colour and icon come from it, never
from a string:

| Kind | Fed by | What the node says |
| --- | --- | --- |
| `You` | `Block::UserBar` | The first line of your message |
| `Prompt` | what `RequestStart` says the request was sent with | `Initial system prompt`, or what changed since the request before (`System prompt and tools updated`); only where something did |
| `Request` | `RequestStart`, `RequestEnd` | Model name, `in → out` tokens, cache read %, time to first token, stop reason |
| `Thinking` | `Block::Thinking` | How long, first line; rides in its request (`inside`), never a card of its own |
| `Text` | `Block::Text` | First line; the last one of a turn is the answer |
| `Draft` | `Block::RejectedDraft` | Which capability sent it back, and why |
| `Tool` | `Block::ToolCall` | The tool's label (verb and target, never its name), size and time (`present::meta`); your own `!cmd` and the window's own runs are `Tool` nodes with `yours` set |
| `Fold` | more than `FAN_MAX` (5) calls in one reply | `6 files`; holds its calls |
| `Waiting` | `ApprovalRequest` to its answer; the question card | How long the turn stood waiting on you, and the answer |
| `Hook` | `HookRunning` | A hook that ran past 300 ms, by its label |
| `Context` | `Compacting`/`Compacted` (with the model call that wrote the summary), `PromptCut`, `Shed` | What was cut, `before → after`; `Shed 2 old tool results`, the tokens freed and the calls |
| `Nudge` | `Nudged` (a guard's own message to the model, by its `NudgeKind`) | `Lulu asked again` and why: `Announced an action, made no call`; what lulu sent, as the model was sent it |
| `Setting` | `ModelChanged`, `ToolsChanged`, `SessionSettingChanged`, `SessionSettingKept` | `Model changed`, `Mode changed`, `Tool removed`, `Tools added`, `Mode kept`; was and is |
| `Unplaced` | what the reducer could not place, counted by kind | `2 events could not be placed`, the kinds on its page |
| `End` | the turn's last block: `Block::Stats`, `Block::Cancelled`, `Block::Incomplete`, `Block::Failed`, `Block::AgentGone` | How the turn ended (`TurnStatus`) |

What the trace holds that the transcript alone does not:

- **Request boundaries.** `RequestStart { n, .. }` and `RequestEnd { n,
  usage, first_token_ms, stop, .. }` are sent where the run opens and closes
  `agent.iteration` and `gen_ai.call`. `usage` carries the cache read and
  creation counts. Every block between the two belongs to request `n`.
- **What a request was sent.** `RequestStart` carries it after redaction
  (`agent::conversation::sent::RequestSent`): the system prompt, the blocks the capabilities
  added to it and at the request's end, each by who added it, the tools, the
  reasoning, max tokens and tool choice. Each piece is known by a version (128
  bits of its SHA-256) and carries its text only when the session's last
  request was not sent that version. The reducer keeps each version once, to a
  bound (`KEPT_BYTES`), and a request by its versions; a `Prompt` node stands
  where they changed ([system-prompt.md](system-prompt.md), "What the trace
  shows of a request").
- **A start per block.** Each node keeps its offset from the turn's start, and
  the turn keeps one wall-clock time, so a frontend can say `15:44:49` and a
  zoomed-out turn can draw its time.
- **Waiting.** The time between an `ApprovalRequest` (or a question) and its
  answer is a node of its own and is taken out of the call's time, so "the
  tool was slow" and "it waited for you" are never the same node.
- **What lulu says on its own, and what changes around a turn.** `Nudged` is
  sent where a guard adds a message of its own (the guards decide; it only
  tells), `Shed` where a request is shed to fit, `ModelChanged` and
  `ToolsChanged` where a rebuild is adopted; `SessionSettingChanged` says what
  a setting was. What arrives with no turn open is kept with the turn before
  it, after its end (before the first turn: above its message); what has no
  place at all is counted in an `Unplaced` node, never dropped in silence. Your
  own `!cmd` is told to the reducer by the frontend that ran it
  (`Transcript::ran_locally`).
- **A call is one call.** A call is known by its turn, its id and how many of
  the turn's calls had that id before it (`CallRef`), since an engine may name
  its calls `call_0`, `call_1` in every reply; the model and ACP are sent the
  id alone.

The events behind the trace change nothing the other frontends draw: the
transcript's drawing ignores them. A saved session's trace is read back from
its record ([A saved session is shown from its record](#a-saved-session-is-shown-from-its-record)).

## What ACP and one-shot do not show, and why

Both hold the answer back until its segment ends (a draft may still be
rejected and neither can take a chunk back), and neither has a screen of its
own, so some of what the TUI and the app draw is not theirs to show:

- **A running command's lines.** `AgentEvent::ToolProgress` carries what
  `bash` has printed before it ends, scrubbed by the run loop as the result is
  (redaction and the characters a terminal would obey) and within the tool's
  budget (`spent` says it is used up); the reducer puts it on the running step,
  where it stays as a partial output if the step settles without its result,
  and the TUI's detail view and the app's pane show it. ACP does not send it
  (its step arrives once, with the result) and one-shot prints no steps.
- **Steps and the footer, in one-shot.** It prints the answer and nothing
  of how it was reached. (ACP sends both.)
- **The live line, the meter and the tray.** An editor draws its own working
  state, and `ContextUsage` is not sent over ACP; the terminal's progress bar
  is the TUI's and the running line over the content the app's (both on the
  SDK's `Signaller`), and ACP sends neither; one-shot prints the answer on stdout and the notices on
  stderr, so a script reads the answer alone.
- **A folded work, the review pane, popovers, the palette, Settings and Help.**
  They are drawn views. An editor has its own folding, diff review, command
  list and settings; the setting commands answer as a table, read-only where
  the TUI has a sheet ([acp.md](acp.md), §10), and a setting is changed with a
  command or in the Lulu home's `config.yaml`.
- **Revert, Commit and the shell and aside cards.** They need a window to ask
  in. ACP runs `!cmd` in the editor's terminal and answers `/aside` as one
  message.
- **Several sessions at once, notifications and the dock badge.** An editor
  hosts its own sessions and notifications; one-shot is one run.
- **The question card.** ACP asks over `session/request_permission`, with the
  card's choices in its words; one-shot never asks: a gated call the permission
  mode (`--permission-mode`) does not allow is denied, and one-shot answers the
  question `ApprovalAnswer::Unattended`, not a person's `Deny`, so the model
  reads that nobody could be asked and why, not that a user said no
  ([approvals.md](approvals.md#what-the-model-reads-when-a-call-is-denied)). The
  words are built in the SDK; a frontend sends the answer only.
- **Queued messages and the esc ladder.** An editor sends one prompt at a time
  and cancels with `session/cancel`; one-shot has one prompt.

What each does show comes through the same blocks, in `agent::present`'s
words. ACP shows the steps (as tool calls, with their diffs), the footer (as the
turn's last thought), the notices and the problems. One-shot shows less: the
answer on stdout, and on stderr the notices, a rejected draft and the problem of
an incomplete turn; it prints no steps and no footer. Stdout starts with the
answer's first line: the blank lines a model writes before it (a newline ahead
of a tool call) are not printed.

## Harnesses to extend before mocking a neighbour

- The ACP server is tested over the wire (`clients/acp/src/protocol_tests.rs`)
  and end to end (`clients/cli/tests/acp_stdio.rs`: `lulu acp` on stdio
  against a loopback fake OpenAI server). Over the wire, the real handlers
  talk to a `FakeAgent` that keeps each session's mode and profile as the
  agent does and plays the `Script` its test declares: the `Turn` each prompt
  is answered with, in order the events it sends, the questions it asks, a
  wait for the cancel, a hold or the agent going away. The fake holds no
  prompt of its own, and a prompt its test did not script fails the test.
- The fetch path is tested against a loopback fixture. Only the SSRF gate's
  test-only loopback allowance is relaxed.
- The TUI is tested by drawing into a buffer (`panels/render_tests.rs`,
  `Frame::for_test`).
- The turn reducer is tested without a client: events in, blocks out
  (`sdk/agent/src/turn/tests`).
- The app is tested by its **screenshot tests**
  (`clients/app/tests/screenshots.rs` and `tests/screenshots/`;
  `harness = false`, run by `just verify`; its suites are one table,
  `suites.rs`, and its boards and flows run on macOS only). A scripted
  session on a held clock is rendered headlessly, dark and light, and
  compared with a reference in `docs/design/app-screens/` (`golden.rs`;
  `-- bless` writes the ones that changed). The same files assert on rows by
  id, their `aria` label and value, and what a click or a key does
  (`boards`, `cards`, `composer`, `meter`, `palette_help`, `review`,
  `sessions`, `settings`, `theme`). `live.rs` runs the real agent on the
  bridge against a loopback fake model: a turn, two workspaces at once, a
  question answered from another session's card, a session found by search.
  A long scenario there is a fixture, a type with a method for each part:
  `TwoWorkspaces` (`sessions/two_workspaces.rs`) holds the second workspace
  beside the first, and `ProjectWorkspace` (`closing.rs`) a third with a
  project config of its own; each part of the scenario is one of its
  methods, called in turn. [app.md](app.md) §11 lists the boards.

## The specs

The TUI follows [tui.md](tui.md), which names where colours, glyphs, formats and
keys come from. Panels are `panels/sheet` sheets that never read keys, edit,
scroll or set the cursor. Changing what the TUI draws updates `tui.md` and its
goldens (`render_tests/screens_tests.rs`). The app follows [app.md](app.md):
changing what it draws updates `app.md` and its references in the same PR, and
it depends on `sdk/` and `capabilities/` only, never on `clients/cli` (the
architecture test). Changing what ACP sends updates [acp.md](acp.md).
