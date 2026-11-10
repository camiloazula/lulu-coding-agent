# Weak-model guards

lulu is tested with small local models, so a rule a model could ignore is
backed by the harness. The guards are structural, and the bad-model suite pins
them.

`sdk/agent/src/runtime/tests/bad_model.rs` runs a scripted model against the
real `io`, sanitizer, grounding and permission capabilities. Add a case there
when a new guard lands.

## Unfinished replies

An unfinished reply gets a retry:

- A stall, a reply that made no tool call after saying it would (it ends with
  a colon, its last line starts "Let me" or "I'll", or it is a run of blank
  lines), or that the server says stopped to call a tool and carried none: a
  nudge, and a call is required on the retry. The nudge says what is true
  and what to do: `Your last reply made no tool call, so nothing ran. Make
  the tool call now.` (for a stop to call a tool that carried none: `Your last
  reply stopped to call a tool, but no tool call arrived, so nothing ran.
  Make the tool call now.`). A stall is nudged again when two tool calls
  have run since the last nudge of the run (`STALL_PROGRESS_CALLS`: the
  call the nudge's retry forces, and one the model made on its own: it
  recovered, and stalled anew), at most three times a run
  (`STALL_NUDGE_LIMIT`); a stall after fewer, or the fourth, ends the turn.
  A call the repeat guard or a gate refused ran nothing, so it is no
  progress.
- An empty reply: one nudge, `Your last reply was empty. Make the tool call
  you need, or give your final answer now.` The retry is not required to call
  a tool, since the nudge offers the answer too.
- A reply that is a tool call written as text which could not be recovered:
  up to two nudges, `Your last message looks like a tool call written as
  text, so nothing ran. Make it as a real tool call, with one of these
  tools: {advertised}.`, with a call required ([the list](#lists-of-tools-name-what-can-be-called-now)).
- A reply cut off: "continue", once.
- A stream that broke mid-call, or a server's word that the model's call
  did not parse (oMLX's `incomplete_tool_call`, `invalid_tool_call`): the
  request is re-sent, once.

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

## A repeat is told what it returned

A call identical to one already made this run (the same tool and the same
arguments once parsed, so JSON whitespace does not make a new one) with
nothing changed since is not run again. The model is told what happened, and
what the first call returned when that is known (`CallMemory`,
`runtime/call_memory.rs`):

```
repeated call: you already made this exact `{name}` call and nothing has changed since, so it was not run again. Its result was: {summary}. Use that, or make a different call.
repeated call: you already made this exact `{name}` call and nothing has changed since, so it was not run again. Use its result, or make a different call.
```

`{summary}` is the earlier result's envelope `summary` (for `bash`,
`exit=N: first line of output`), else the first line of a bare `{"error": …}`
(a denial's words, a decode error's): one line, at most 200 bytes, a cut one
ending in `…`. The second text is for a result that says neither. The run loop
keeps it beside the repeat guard's count, keyed by the same signature, so the
two live and go together. A repeat that is only the same call sent again
counts toward the refused-call streak and ends the turn like any other loop.

A change of the workspace, for this guard, the redundant-result guard, the
gathering budget and the work ledger (all four reset by it), is a call that
succeeded, whose tool is not read-only, that is not gathering, and that did
not leave a file as it was.

- `write`, `edit`, and a `bash` line that writes a file outside scratch
  (`WritesFile`) or whose first program is no inspection program (`cargo
  test`, `sed -i`, `cp`, `mv`, a build) are changes. A line that starts with an
  inspection program and is neither (`Unknown`, which may change files) is not:
  it is treated as a read
  ([below](#a-shell-line-has-one-of-three-outcomes)).
- A `write` of the bytes the file already holds is not. The io tool answers
  `ok` with the summary `UNCHANGED {path}: it already has exactly this
  content`, writes nothing, touches no file and marks its `data` `unchanged`
  (`created` is false, no diff); the run loop reads the summary
  (`capabilities_core::is_unchanged_result`, only of a `write`) and resets
  nothing, no earlier `read` of the file is superseded, and the edit retry
  guard counts it neither as a landed change nor as a failed edit. The same
  write again is a repeat and is refused with that summary. A frontend reads
  the marker (`present::write_unchanged`): no diff, and the step's meta says
  `unchanged`, not a new empty file's `+0`; grounding records no write for
  it (R5 still bounces "I changed X" after it, and the read of the file
  stands). An `edit` whose `old_str` and `new_str` are the same text is an
  error, `old_str and new_str are the same text, so nothing would change`,
  before the file is read.

A result the request no longer carries is not a result the model has. When the
run loop sheds a tool result (`[earlier tool output elided to fit the context
window — re-run the tool if you still need it]`), the repeat guard forgets
that call the first time: its count, its line of the work ledger (the ledger
the request carries is rewritten, not left to the next), the redundant-result
guard's record of its body and the summary kept for it. The re-run the stub
invites runs. **Once a call a run:** if a result of the same call (the same
tool and arguments) is shed again, the call is not forgotten, a repeat of it
is refused as any repeat is, and the stub reads `[tool output elided again: it
does not fit the context window. Ask for less: a line range, a narrower path
or a filter]` (a body with a spill path keeps the stub that names the path, the
way to get it). So a model with a window too small for a result ends by the
refused-call streak after one free re-run, five requests in all, and not at the
iteration cap; the free re-run is counted per run and survives a change of the
workspace. Every path that stubs results does this: a request over the
proactive budget (the turn's own results), a request over the soft input
budget (the working copy sent), the shed after the server refused a request as
too large, and the shed after a silent cut ([Engines](engines.md)). A shed
result is matched to a call of this run by the run that made it (its message
carries the run's id) and by the body it had, never by call id alone: a
provider may reuse `call_0` in every response, `recovered-1` starts over each
run, and the carried history of earlier turns holds ids of its own; such a
result forgets nothing. A stub of a read superseded by a change, and a failure
cut to its code and summary, are not sheds in this sense: a change clears the
guards anyway, and a failure is not a result to reuse.

The one call the repeat guard lets through is the `read` the retry guard waits
for (below), and only when its arguments decode: a `read` the tool cannot run
gives the model no lines, and sent every turn is a loop like any other.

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
  `edit` of a path lands (a `write` of what the file already held does not),
  every earlier `read` result of that path in the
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
  a cut failure is smaller than one. The result a stub replaces is forgotten
  by the repeat guard and the work ledger, so the re-run the stub invites
  runs ([a repeat](#a-repeat-is-told-what-it-returned)).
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

## A shell line has one of three outcomes

A weak model explores and writes through the shell. A test of a line's first
word cannot tell `cat f.c` from `cat > f.c << 'EOF' …`, and a test that wants
the whole line proven read-only calls the ordinary look-around lines (`find .
| xargs grep -n TODO`, `cat f | awk …`) changes, which resets the repeat guard
on every run and lets a model loop on one to the iteration cap. So a `bash`
line is classified once, by `capabilities_core::classify_shell_line`
(`ShellLineKind`), and every guard asks that:

| Outcome | Which lines | Gathering call | A successful run | Hint |
|---|---|---|---|---|
| `Reads` | every command is an inspection program or a pure filter, none with a writing form, nothing unmodelled, no file written (devices aside) | yes | no change of the workspace | the first of a turn, when it redirects to no file |
| `WritesFile` | redirects or `tee`s to a real file that is no scratch and no device, whatever the programs are (`cat > prog.c << 'EOF'`, `echo x > f`, `make > build.log`) | no | a change of the workspace | never |
| `Unknown` | starts with an inspection program, and is neither: another program later in the line (`find . \| xargs grep x`, `cat f \| awk …`, `grep x f \| sed -n 1,5p`, `ls && rm x`, `cat f \|\| echo missing`), a writing form (`find -delete`, `-exec`, `sort -o`), a construct the tokenizer does not model (`wc -l $(find …)`, `ls $(pwd)`), or a redirect to a scratch file | yes | **no change of the workspace** | never |
| not an inspection | the first program is not one (`cargo test`, `sed -i`, `cp`, `LANG=C ls`, `echo hi`) | no | a change of the workspace | never |

**An `Unknown` line may in fact change files, and the guards treat it as a
read all the same.** That is deliberate: it is how every line that started
with an inspection program was treated, and it bounds a model that repeats
one (the repeat guard counts it, and a run of it ends by the refused-call
streak after about four requests). The price is that `ls && rm x` followed by
`ls` is refused as a repeat, though the file is gone. For the same reason a
scratch file that a line rewrites (`grep x . > /tmp/g`) is not seen as
changed by the repeat guard.

What the words mean:

- An inspection program is one of `SHELL_INSPECTION_COMMANDS` (`ls`, `cat`,
  `grep`, `head`, `find`, …); the first command (a leading `cd <dir>` aside)
  must be one, by its first word. A pure filter is one of
  `SHELL_FILTER_COMMANDS` (`head tail sort uniq wc cut tr nl grep rg egrep
  fgrep column less more`), allowed after it in `Reads`. Not `sed`, `awk`,
  `xargs`, `sh`, `echo` or any other program.
- A writing form: `find` with `-delete`, `-exec`, `-execdir`, `-ok`,
  `-okdir`, `-fprint*` or `-fls`; `sort` with `-o` or `--output`; `uniq` with
  an output file; `tree -o`; `fd -x`; `rg --pre`.
- Not modelled (`ShellLine::unmodelled`): a command substitution or backticks,
  `$'…'` quoting, `$(( ))` and `(( ))`, a `<>` redirect, a redirect whose
  target is not a word (`> >(cmd)`), a function definition.
- The tokenizer (`shell_line.rs`) reads the line as a shell does: quotes and
  escapes taken off, operators told from words, a heredoc's body skipped (and
  a `<<` inside `$(( ))` no heredoc), a comment ignored, a `>` inside `[[ … ]]`
  a comparison. A line **redirects to a file** with `>`, `>>`, `>|`, `&>`,
  `&>>` or `>&file` (with or without a descriptor: `2> err.log` writes
  `err.log`), or a `tee` in it names one (`sudo tee out`, `tee -a log`),
  anywhere in the line. Not a file: a device (`/dev/null`, `/dev/stdout`,
  `/dev/stderr`, `/dev/tty`, `/dev/fd/N`), a descriptor copy (`2>&1`,
  `>&2`), input (`<`, `<<`, `<<<`), a `>` in quotes or in a heredoc's body.
- **Scratch** is a file below `/tmp`, `/var/tmp`, `/private/tmp`,
  `/private/var/tmp` or the process's temp folder (not the folder itself, no
  `..` in the path) **and below no workspace root**: a workspace that itself
  lives in a scratch folder is still the workspace, so `cat > /tmp/proj/main.c
  << 'EOF'` there is `WritesFile`. Paths are compared in every spelling of
  both sides (given and canonical: `/tmp` is `/private/tmp` and
  `/var/folders/…` is `/private/var/folders/…` on macOS). A relative target
  is under the shell's folder (`shell_cwd_now`, the first root before the
  first command) when the line does not itself `cd`, and is a real file when
  that folder is unknown or the line moves the shell. The run loop passes the
  roots and the folder (`ShellScope`); a caller with none treats nothing as
  inside the workspace.

What follows from the outcome:

- The hint, `inspection_hint` in a `bash` result, is said once a turn: to the
  first `Reads` line that redirects to no file (scratch included; an `Unknown`
  line is never told it "only reads"), in the session's state (reset when the
  turn, the run id, changes), and never again until the next turn. A line that
  a capped `read` told the model to run is not that command either: a `read`
  that ends with a shell line (`head -n 400 'f' | tail -n 200`, `grep -n
  <word> 'f'`, `head -n N 'f' | tail -n 1 | head -c …`) records the file as
  the shell line names it, `read`'s result being the only place those lines
  come from, and a later `bash` command with that file among its words (quotes
  taken off, or placed the way `read` places a path) is that line or a variant
  of it, and gets no hint and does not use the turn's one up. A later `read` of
  the file that did not end with a shell line takes it off the record.
- The sanitizer, which keeps a file's text byte for byte in what a command
  prints, asks only for the first program (`runs_inspection_program`): `cat f
  | tee g` still prints `f` to the model.

A `WritesFile` line run again and again is a change each time, and resets the
guards each time, as it must: `echo x > f` repeated with a `cat f` between is
not bounded by the repeat guard, which bounds only what changes nothing.

A call's signature does not depend on the order of its arguments' keys:
`{"path":"a","start_line":1}` and `{"start_line":1,"path":"a"}` are one call,
with one count and one free re-run (`canonical_json`, which the repeat guard,
the call memory and the work ledger share).

## Gathering calls

A gathering call (`ToolIdentity::is_gathering_call`, including a `bash` line
that is `Reads` or `Unknown`, such as `cat f`) is not a change and never resets
the run's guards.
It counts toward a budget of `GATHERING_BUDGET` (24) calls since the last
change of the workspace; a change starts the count over. A call that runs past
a spent budget (the `read` the retry guard waits for, a read while a gate's
refusal waits) is exempt and not counted, so the count is never more than the
budget and the numbers below are what the budget does.

- At two thirds of the budget (`GATHERING_NOTICE_AT`, 16), once a budget, the
  model is told: `You have made {made} read and search calls since your last
  change; {left} more will run. Use them for what you still need, then make
  your change or answer.` `{made}` is the count and `{left}` the budget less
  it: the calls that will run. The opening look at a project is not remarked
  on.
- When the budget is spent, a further gathering call is refused: `read and
  search calls are used up for now: 24 have run since your last change, and no
  more of those will run until you change something. Other tools still work:
  make the change you were preparing, or answer with what you have.` It does
  not point at a command, since only a line that is no inspection restarts the
  budget. Requests stop offering the gathering tools until a change. A refusal
  is not a repeat: it does not count toward the refused-call streak.

## Lists of tools name what can be called now

A message to the model that lists tools lists the tools of the request it is
answering, not every tool the run registered: the gathering tools are gone
once their budget is spent, and a deferred tool is not advertised until it is
loaded.

- A call to a tool that does not exist: `unknown tool: {name}. The tools you
  can call now: {advertised}. Call one of these by its exact name, or answer
  if you already have enough.` When a deferred, listed tool is not advertised
  and `search_tools` is, it adds ` More can be loaded with `search_tools`.`
- A reply that is a tool call written as text: the text under
  [Unfinished replies](#unfinished-replies).

The list is what the last request advertised (`Advertised`, in the run's
state); before the run's first request it is the tools not deferred.

The work ledger the request carries (`Already done this run (a repeat returns
the same result):`, one line per call done) lists only calls whose result the
request still carries.

## Grounding

Grounding keeps claims tied to what tools observed. Its checks are listed in
the header of `capabilities/grounding/src/lib.rs`. One detail: R10 needs a
search's count to be complete (`text_search` and `ast_search` report
`truncated`) before it rejects a claim above it.

## Checking against a real model

`just dogfood` (ignored by default) asks a real model a question about this
repository and checks the answer. `just promptbench` runs four small coding
tasks and prints one table. Both are manual and need a model.
