# Weak-model guards

lulu is tested with small local models, so a rule a model could ignore is
backed by the harness. The guards are structural, and the bad-model suite pins
them.

`sdk/agent/src/runtime/tests/bad_model.rs` runs a scripted model against the
real `io`, sanitizer, grounding and permission capabilities. Add a case there
when a new guard lands.

## Unfinished replies

An unfinished reply gets one retry:

- An announced action with no call: a nudge, and a call is required.
- A reply cut off: "continue".
- A stream that broke mid-call: the call is re-sent.

Then the turn ends `RunEnd::Incomplete`.

## Stopped streams

Two stops are not retries of an unfinished reply and never end the turn
incomplete on their own:

- A thought past its limit, or one that says a block a third time, back to
  back: the stream is dropped, nothing of it is kept, and the step is asked
  again without reasoning, which has no limit and no watch, so the stop
  cannot recur within the step; a later step that thinks again may be stopped
  again, each stop spending one iteration ([engines.md](engines.md), "The
  client-side thinking cut-off").
- A reply that says a block a third time: the stream is dropped and the reply
  is kept up to where the loop began, as a finished answer
  ([engines.md](engines.md), "Stopping a repeating reply").

Any next message resumes an unfinished turn (incomplete, errored, cancelled):
the model sees a journal note and the question instead of it, and must call a
tool (`conversation/recovery.rs`). A second stall gives up. `/retry` starts
over.

## The project guide

The system prompt only names the project guide (`CLAUDE.md` or `AGENTS.md`), so
reading it is structural: `capability-workspace-context` refuses the session's
first `write` or `edit` until the model has `read` the guide in that session.
The refusal names the file and never carries its text, so the guide reaches the
model once, as the result of its own `read`; a `cat` through `bash` does not
count. A call under a borrowed name (`create_file`) is the same call: the name is
resolved before any gate sees it. A workspace with no guide is unaffected, and
so is one whose guide has gone since lulu started or a call the caller already
approved. The `off` profile (`/profile off`, or `none` in config) turns the whole
thing off for a session: it reads no guide and no skills, names no guide in the
prompt and holds no write. A read of the guide made before `off` still counts
when the session returns to a profile with a guide; one made while `off` does
not. A new, cleared or resumed session starts unread, and so does a
session that switches to a profile with another guide.

## Refused calls are not repeats

A call a gate refused is counted toward the repeated-call limit like any other,
but once another call has run since (even one that failed), it is forgiven: what
the gate wanted (a read, say) may have happened, so sending the same call again
is not a repeat. With nothing run in between, the same refused call is still
stopped. A call that never ran (refused as a repeat, malformed, or over the
gathering budget) forgives nothing.

While a refusal waits, gathering is open even if its budget is spent, and the
next request still offers the read tools. The refusal may be asking for a read
(the guide), and the budget tells the model to make its change. The call that
runs closes the budget again.

## Reads run in the manual mode

A weak model reads a lot before it writes, and a question on every `ls` or
`git status` is most of what a manual-mode session would ask. So a `bash`
line the shell guard finds safe and reads-only inside the workspace (`ls`,
`git status`, `rg TODO src`) runs without a question; one that changes the
machine, reads beyond the workspace (`cat ~/.ssh/id_ed25519`) or that the
guard cannot read in full, still asks ([Approvals](approvals.md#inline)). A
line that carries a credential (a key pasted into a `grep`, a token after
`Authorization:`) asks whatever else it does: the secrets guard reads the
line itself, and the ask names the kind of key with a masked target. The
bad-model suite pins it: a default-mode run lists files without being asked,
is asked before it reads a key, and is asked before a line that holds one
runs, with the key on no part of the question.

## File paths are judged before they are read

A `read` of a key (`~/.ssh/id_ed25519`) asks like any risky call, though `read`
is read-only, and a `write` or `edit` inside the workspace needs no model
request in `Auto`: the file guard clears it, and asks about the rest. A
search (`text_search`, `ast_search`, `repo_map`) is read the same way by its
root, so a search of the project runs unasked and one rooted at a key asks;
so are a `describe_image`'s path and an MCP call's path, address and
command arguments ([Approvals](approvals.md)). A tool that is not canonical
declares what a guard reads in its arguments (`#[tool(guards(...))]`), and
the gate judges the call by the declaration, not by the tool's name. The
bad-model suite pins the key, read, searched and declared.

## Gathering calls

A gathering call (`ToolIdentity::is_gathering_call`, including `bash`
inspection such as `cat`) is not a write and never resets the run's guards.
After `GATHERING_BUDGET` of them with no successful write, they are refused and
requests stop offering them.

## Grounding

Grounding keeps claims tied to what tools observed. Its checks are listed in
the header of `capabilities/grounding/src/lib.rs`. One detail: R10 needs a
search's count to be complete (`text_search` and `ast_search` report
`truncated`) before it rejects a claim above it.

## Checking against a real model

`just dogfood` (ignored by default) asks a real model a question about this
repository and checks the answer. `just promptbench` runs four small coding
tasks and prints one table. Both are manual and need a model.
