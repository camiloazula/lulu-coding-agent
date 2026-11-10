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
- A stream that broke mid-call, or a server's word that the model's call
  did not parse (oMLX's `incomplete_tool_call`, `invalid_tool_call`): the
  request is re-sent.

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

## A call that cannot decode asks nobody

A weak model sends `bash {}`. The call is answered with the tool's decode error
(`tool argument decode failed: missing field `command``) before any approval
question, in every mode, and never runs; with the error in hand the model can
fix the call, where a question (or a `denied` nobody was asked for) told it
nothing ([Approvals](approvals.md#a-call-that-cannot-decode-is-not-asked-about)).
The bad-model suite pins it (`tests/bad_model/undecodable_args.rs`).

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

## Results a later step made wrong

A weak model reads what is in front of it, so a result that has stopped
being true misleads it more than a missing one would. Four guards in the
run loop (`sdk/agent/src/runtime/poison.rs`) take such results out of the
request or stop the loop they feed. Each keys on the tool's identity and the
path its call names (`./src/../a.rs` is `a.rs`), never on a frontend, and
the bad-model suite pins each one (`tests/bad_model/poisoned_results.rs`).

- **A read of a changed file is superseded at once.** When a `write` or
  `edit` of a path lands, every earlier `read` result of that path in the
  turn becomes `[superseded: a.rs changed after this read (step N); read it
  again before quoting or editing it]`, N being the step of the turn that
  changed it. Only the body changes, so every call keeps its result. Without
  it the model copies its next `old_str` from lines that are gone, and the
  edit fails on text it can see. A read made after the change is the file
  as it is and stays whole. The conversation carried from earlier turns is
  left as it was saved. The tail's list of files read this turn leaves a
  changed file out until it is read again
  ([the system prompt](system-prompt.md#the-files-read-are-the-files-read-and-not-changed)).
- **A failure is read whole once.** A failed result older than the newest
  tool results is cut to its `code` and `summary`
  (`capabilities_core::error_essentials`; a bare `{"error": …}` keeps the
  first line of its error as the summary). The model has answered the
  detail already; on every later request it only repeats a dead end (the
  third slightly-varied failing edit carried three hints). A failure that
  carries `data` is not cut: that is the output of something that ran (a
  command that exited non-zero, with its compiler or test output), which the
  model fixes from over several steps; it is not only why the call failed.
- **Shedding takes what misleads first.** When a request is over its
  budget, every failure without output (the newest included) is cut and
  every superseded read stubbed, in the carried conversation too, before any
  body the model can still use; then the oldest bodies go as before, a
  failure with output among them. Neither a superseded
  read nor a cut failure is ever stubbed over: the stub would say less, and
  a cut failure is smaller than one. Before, the shedder took the oldest
  result whatever it was: a fresh `read` of the file about to be edited went
  before a failure's long hint.
- **The retry guard.** After two `edit` or `write` calls of one path failed
  in a row with no `read` of it between (`FAILED_EDIT_LIMIT`), the next one
  is refused without running, like a repeated call, with `read a.rs before
  editing it again: your last two edits of it failed`. A model that keeps
  missing its `old_str` is editing from lines it no longer has, and only a
  read gives them back. A `read` of the path lifts the refusal, whatever it
  found (a missing file is news too); a change that lands resets the count;
  a call the person denied is no failure of the model's. The read it asks
  for runs even where the repeat, redundant-result or gathering-budget
  guards would refuse it: they reason that the file has not changed, and
  its lines are what the model has lost. A refusal the model only re-sends
  counts toward the refused-call streak and ends the turn like a repeat
  loop.

The turn's saved messages hold this view of the results, as they hold shed
stubs: what the model was sent, not what a frontend drew (it had every
result whole as `RunEvent::ToolEnd`). A test of what a tool returned reads
the requests (`results_as_sent`).

## Sandbox refusals say what is allowed

A command the OS sandbox refused fails with the shell's `Operation not
permitted`, which a small model reads as a flaky command: it retries the
same line, or reaches for `sudo`. The `bash` result of such a refusal carries
a `sandbox` field with what the sandbox allows and that a write elsewhere
needs the user's approval, the same words each time, so the model is told
once per call and never more loudly ([sandbox.md](sandbox.md), "A refusal is
readable"). The guards still deny a `sudo` write in Bypass and ask in the
other modes.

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
