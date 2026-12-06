# The system prompt

## Each fact is stated once, in the section that owns it

- `sdk/agent/src/prompts/SYSTEM_PROMPT.md` is the identity.
- `SYSTEM_INSTRUCTIONS.md` is the Workflow (Inspect, Modify, Test, Report) and
  the Rules, and names no tool.
  Two lines are about evidence and cost: the Test step prefers the narrowest
  run (`cargo test -p <crate>`) to the whole workspace, and a rule says to
  state when only part of a file or a capped search was seen, since finding
  nothing there is not proof of absence. `clients/cli/tests/request_size.rs`
  pins the system message's bytes.
- A capability's `Capability::instructions()` returns text for the
  `WorkflowStep` where its tools are used, so a capability that is off leaves
  nothing behind. Each capability's guidance sits in its own `prompts/` folder.
- Facts about the workspace go in the workspace block: the date, the
  session's id (the one thing in the request that names it, and fixed for the
  session; a run with no session has no such line), the working
  directory and its git branch, then, when the working directory is in a linked
  git worktree whose main checkout can be named (the common git directory is
  a folder named `.git` that is neither bare nor has its working tree
  elsewhere), a `Git worktree of` line naming that checkout, then, when the
  working directory holds other checkouts of its repository below it (linked
  worktrees, which every tool leaves out of a search), an `Other checkouts
  inside it` line with the first three by the path the file tools take and how
  many more (`a, b, c and N more (git worktrees of the same repository, each a
  copy of these files)`), looked for once at a turn's first request and fixed
  for the turn like the skills index (`TurnFrozen`, thawed in `after_turn`), so
  the start of a request does not move inside a turn, then, for a
  project with more than one
  source ([projects](projects.md)), one `Other source folder` line per other
  source with its branch when it has one. The block names no project: the
  capability reads the folders, not the record. The project guide is named,
  never inlined.
- Lists that change go in the tool-search note, the skills index or the tail.

`sdk/agent/src/system_prompt.rs` pins it.

## Every sentence is true of the run it is sent to

The reader is a small local model that takes each sentence literally, so a
sentence that is false in some run teaches it to disbelieve the rest. The
prompt says only what holds:

- `# Tool results` explains the envelope once. `error` is "it failed or was
  refused": a call the run loop did not run is the same envelope (`code`
  `error`, an `error`, no `summary`; see
  [tool metadata](tool-metadata.md)).
- `# Rules` ends the loop's two faults with what is true of them. The model
  reads and runs things itself and does not ask the user to paste code or run
  a command. It sends the same call again only when something changed or a
  result tells it to (a shed result's stub says to run it again), since
  otherwise its result, or its refusal, is the same: a test run again after a
  fix is the same call, and what changed is the workspace. When a call is
  refused or denied, it does what the result says, or does the task another
  way (the rule does not say the call did not run: a result replaced after the
  call ran is not a refusal of that kind).
- The io capability says what `read` shows (`N: text` lines, a directory
  listing) and the one reason to use it over `cat` in `bash`: `edit` works
  from the lines `read` returned. `bash` runs builds, tests and scripts; the
  prompt says nothing of where, because the OS sandbox is on by default and
  what it stopped is said in the result that it stopped.
- The grounding capability says that a search with no hits is "I did not
  find X". It says nothing of a spilled result: the marker in the result
  carries the path and the instruction, and an answer that quotes an unread
  spill is bounced.
- `# Rules` says that `[redacted:…]` stands for a value hidden from the model,
  that it never types it into a file or a command, and that when the real
  value is needed it lets a command pass it along (a pipe or `>`). The rule is
  in the base prompt and not in the redaction capability: the redaction at the
  request boundary runs in the SDK whether or not that capability is
  registered, so the markers reach the model either way. The engine, which
  scrubs every request, leaves that sentence as it is (a test pins it).

## A request keeps its start

Same-all-turn text goes in the system prompt (`append_system_context`). What
changes goes at the end (`append_tail_context`). Engines cache the start of a
request, so a block that moves is evaluated again on every request.

That start, the static floor (the system prompt, the workspace block, the
tool-search note and the advertised tool schemas), is paid on every request of
every turn. `clients/cli/tests/request_size.rs` pins its size in bytes, taken
from the first request the real binary sends, within 1% either way; a change
that moves it updates the constants there, and `just request-size` prints its
tokens on a live engine for the pull request.

## The tail says nothing the request already says

Memory's recall (`capabilities/memory/src/recall.rs`) adds two blocks to the
tail of every request: the outputs saved to files and the task state. Each
leaves out what the request it is added to already shows:

- the task state's `Latest user request` is left out when the run the request
  belongs to journaled it: it is the user's message right above (a turn that
  resumes an unfinished one restates the question in its note). It stays when
  the request is an earlier run's, as after approving deferred calls. With
  nothing else observed, the first request of a fresh turn has no
  `# Current task state` block at all;
- a spill whose offload marker (`spill::offload_marker`) is still in a tool
  result, or in an answer, of the request is left out of `# Outputs saved to
  files`: the model has its path in front of it. A spill whose marker was shed
  or compacted away is listed, which is what recall is for.

### The task state is bounded item by item

The events file on disk keeps every command whole. `history_lookup` shows each
event as it records it: a command is cut to about 160 characters there
(`target`, cut with `...`), and a `search` still matches the whole command. The
task-state block shows each item bounded, so a long command or error never
rides in every later request. (`capabilities-core/src/history/state.rs`.) The
bounds are per-item display bounds, not a threshold on the context, so they are
constants and not `WindowPlan` fields. The headings and their order are fixed.

| Line | Shown |
|---|---|
| `Latest user request` | one line (whitespace runs become one space), the first 180 characters |
| `Modified files`, `Inspected files`, `Cancelled-run effects`, `Recoverable artifacts` | the newest 8 paths, each whole on one line: a path is what the model `read`s next, so it is never cut, and a line break or other control character in it is shown as U+FFFD |
| `Passed commands`, `Failed commands` | the newest 5 of each, newest last, one per line under the heading (below) |
| `Recent tool errors` | the newest 4, each on one line, the first 120 characters and `…` |

A command is told from another by its whole text, never by what is shown of
it, and is in one list only, by its latest outcome: one that failed and later
passes leaves `Failed commands`, and the reverse. Running the same command
again moves it to the newest place. That holds only while the shell stays in
one directory: `bash` keeps its working directory between calls (the tool
records the `pwd` the call ended in), so after a call that has a `cd`, `pushd`
or `popd` in it the same text is another run, and an earlier outcome stays in
the other list (`pytest` fails, `cd ../b`, `pytest` passes: both are shown). A
blank command is not recorded. Each command is the line that identifies it, as
it ran:

```
- Failed commands:
  - cd frontend && npm test
  - python3 - <<'EOF'…
```

That line is the first one that is not blank, a comment (a shebang too), or
only setup (`cd …`, `set …`, `export …`, `source …` or `. …`, an environment
assignment). The directory is kept: a leading `cd <dir> &&` stays on the line,
and a line that follows one that was only `cd <dir>` is shown as `cd <dir> &&
<line>` (the last such line before it), so `cd frontend && npm test` and `cd
backend && npm test` read differently. The line is cut to 80 characters, `…`
following when it was cut or when a later line has substance (one that is not
blank, a comment or only setup). A command with only such lines shows its first
non-blank line. Lines end at `\n`, `\r`, U+2028, U+2029, U+0085, a vertical tab
or a form feed, and a control or other hostile character in a command is shown
as U+FFFD (`mark_hostile`), as in a path. Nothing else is replaced. Two
different commands may show the same text, and both are listed.

The `…` that marks a cut is not counted in the characters. Cuts are on
character boundaries. With the lists fixed in number and every item but a path
bounded, everything but the paths is at most 1,800 characters whatever the
session did, and the four path lists add at most 32 paths, each as long as the
path and 2 for its separator; the paths are bounded by their number alone. With
paths of 139 characters (a spill path) the block is at most about 6,300
characters.

### The files read are the files read and not changed

Grounding (`capabilities/grounding`) adds `Files you read this turn, unchanged
since: a.rs, b.rs`, in the order first read, at most 20, and omits the line when
there is nothing to list. A file is listed while two things hold:

- no successful `write` or `edit` has changed it since its last read this turn
  (a failed change changes nothing, and a file the turn only wrote was never
  read, so it is not listed). The run loop replaces an earlier `read` of a file
  so changed with a `[superseded: …]` stub;
- the file on disk still has the length and modification time (a fingerprint,
  taken without following a symlink) it had when it was last read. This is how
  a change made any other way is known (`sed -i`, a redirect or heredoc in
  `bash`, a formatter, `git checkout`), and a deleted file or one that cannot be
  examined is not listed. It is a cheap fingerprint, not a comparison of
  contents: a rewrite that keeps the length and lands inside the file system's
  time resolution is not seen. Each request examines at most the 20 files it
  would list.

A file read again after a change is listed again. The line says what the
ledger knows; it does not make a stub of a `read` the shell made out of date:
only a change by `write` or `edit` is superseded in the request. The
read-before-edit gate (R4) is not changed by it; it asks only that the file was
read or written this turn.

The work ledger the run loop adds is not recall and is unchanged.

## A note for one request

What the model must know once, because something happened outside its turn,
goes at the end of the next request and nowhere else: a revert the person made
(`present::reverted`, `present::removed`, one line each) is told with the
request that follows it and not repeated. The run loop adds it before the
capabilities' own tail blocks and forgets it once the model has answered the
request that carried it, so a failed or retried request carries it again.

## What the trace shows of a request

The run says what each request was sent with the request's start
(`agent::sent`), taken where the request is whole and after redaction, so
the trace holds only what the model read: the system prompt the run
composed, each block added to it and at the request's end under the
capability that added it (the dispatcher notes what grew while each
capability's `before_request` ran; the work ledger and a revert note are
the run's own), the tools offered, the reasoning, max tokens and tool
choice. Each piece is known by its version, the first 128 bits of the
SHA-256 of its text, and the session keeps the versions its last request
was sent, so a text rides with the event only when the request before it
was not sent that version (a block: from the same capability; a tool:
among its tools): always on the session's first request, and on the first
after a resume or `/clear`, which start with nothing kept.
Watching the request changes nothing in it: the pieces are read from what
was built, never built again. The Trace view shows a Prompt node where the
system prompt, the tools or the blocks changed ([app.md](app.md) §16).
