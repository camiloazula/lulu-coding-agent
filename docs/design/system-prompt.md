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
tail of every request: the spilled outputs and the task state. Each leaves out
what the request it is added to already shows:

- the task state's `Latest user request` is left out when the run the request
  belongs to journaled it: it is the user's message right above (a turn that
  resumes an unfinished one restates the question in its note). It stays when
  the request is an earlier run's, as after approving deferred calls. With
  nothing else observed, the first request of a fresh turn has no
  `# Current task state` block at all;
- a spill whose offload marker (`spill::offload_marker`) is still in a tool
  result, or in an answer, of the request is left out of `# Spilled outputs`:
  the model has its path in front of it. A spill whose marker was shed or
  compacted away is listed, which is what recall is for.

The work ledger the run loop adds is not recall and is unchanged.

## A note for one request

What the model must know once, because something happened outside its turn,
goes at the end of the next request and nowhere else: a revert the person made
(`present::reverted`, `present::removed`, one line each) is told with the
request that follows it and not repeated. The run loop adds it before the
capabilities' own tail blocks and forgets it once the model has answered the
request that carried it, so a failed or retried request carries it again.
