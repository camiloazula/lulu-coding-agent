# The system prompt

## Each fact is stated once, in the section that owns it

- `sdk/agent/src/prompts/SYSTEM_PROMPT.md` is the identity.
- `SYSTEM_INSTRUCTIONS.md` is the Workflow (Inspect, Modify, Test, Report) and
  the Rules, and names no tool.
- A capability's `Capability::instructions()` returns text for the
  `WorkflowStep` where its tools are used, so a capability that is off leaves
  nothing behind. Each capability's guidance sits in its own `prompts/` folder.
- Facts about the workspace go in the workspace block: the date, the working
  directory and its git branch, then, for a project with more than one
  source ([projects](projects.md)), one `Other source folder` line per other
  source with its branch when it has one. The block names no project: the
  capability reads the folders, not the record. The project guide is named,
  never inlined.
- Lists that change go in the tool-search note, the skills index or the tail.

`sdk/agent/src/system_prompt.rs` pins it.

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
