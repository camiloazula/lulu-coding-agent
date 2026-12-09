# Plan: what session 20261205-205516 got wrong

Session `20261205-205516-lulu-coding-agent-d0d53c38…`, app, oMLX on
`localhost:8000`, `Qwen3.8-35B-A3B-Distill-mlx-4Bit`. Two turns:

1. "Is this project human readable, does it follow proper design patterns,
   find workarounds and messy code." Ran 10 min 15 s, 11 requests, 27 calls,
   and ended `<turn_incomplete reason="truncated">`. The report was on
   screen, but the conversation kept none of it.
2. "What is this session id?" Cancelled by hand after 41 s.

Sources: `~/.lulu/sessions/<id>.{jsonl,trace}` (the trace's `log` and
`blocks`), `.lulu/sessions/<id>/events.jsonl`,
`~/.lulu/logs/lulu.log.2026-12-05`.

## Where the 615 seconds went

| Requests | Time | What |
|---|---|---|
| 1–9 | 102 s | 27 calls: looking at the project |
| 10 | 224 s | 45 s to the first token, 48 s thinking, 131 s writing the report. Thrown away. |
| 11 | 288 s | The same request again: 12 s thinking, 272 s writing the report. Thrown away. |

512 of the 615 seconds went on two answers that lulu discarded. The replay in
fix 2 shows the answers were complete.

The fixes are in the order to do them. Each is its own PR, gated by
`just verify`.

## 1. Record what a broken stream held

**What happened.** The trace keeps the first 20 lines or 2 KB of every block
(`turn/trace/saved.rs:45`). That was enough to see how the reports began and
where the server cut into request 10's text. It was not enough to say whether
the reports were complete (it took the replay in fix 2), because the end of
each is missing. Also missing:

- the calls the server delivered (the log line alone names `NAME`);
- the server's own error: its code (`invalid_tool_call`) and message. The log
  says only "the stream broke during a tool call";
- the tokens used. oMLX sends no usage with the error, and the trace records
  0 in and 0 out as if it were a count, so the turn's total (149,672 in)
  silently leaves out its two largest requests.

**Fix.** When a stream comes back `Truncated`, the trace records:

- the head and the tail of the text;
- each call the server delivered: its name and argument bytes;
- the server's error code and message;
- the usage as "not reported" when the server sent none, never as zero.

**Where.** `sdk/agent/src/runtime/run_loop.rs` (the `is_truncated` branch),
`sdk/agent/src/turn/trace/saved.rs`, and the frontends' trace views, which
show the new fields through `agent::turn`.

**Test.** A bad-model test (`runtime/tests/bad_model.rs`, `broken_call_turn`)
asserts that the trace holds the tail, the delivered call, the error code and
an unreported usage.

## 2. Code quoted in an answer must not end the turn

**What happened.** With its read tools gone (fix 4), the model wrote its
report. In a table of workarounds it described `tool_recovery.rs` by quoting
that file's doc comment: `<function=NAME>` and `<tool_call>`
(`sdk/agent/src/runtime/tool_recovery.rs:4`). The trace shows what oMLX did
with that:

- It removed both tags from the text. The saved text picks up at
  `` ` and `` blocks. ``, with nothing between the backticks.
- It opened a tool call named `NAME`.
- It kept streaming the report. The saved text carries on through more table
  rows and into section 4, "Messy code".

**Replayed 2026-12-05** against oMLX 0.7.3 with the same model, asked to
quote both tags in a markdown answer
(`sdk/providers/tests/fixtures/engines/omlx/error-quoted-call-stream-openai.sse`).
It reproduces exactly:

1. oMLX strips both tags from the text.
2. Between two content deltas it sends a whole tool call: an id, the name
   `NAME`, the arguments `{"KEY": "VALUE"}`.
3. It streams the rest of the answer to its end.
4. It sends an error event, code `invalid_tool_call` ("Model output contains
   an unrecoverable tool call"). There is no `finish_reason` and no usage.

lulu classifies that error as a broken call (`BROKEN_CALL_CODES`,
`http/error.rs:80`), which is `Truncated`. The answer was complete, and lulu
threw it away.

The resend (`run_loop.rs:325`) sent the identical request. The model wrote
the report again and got the same error. This time no call was delivered
before it, so lulu had no call name: the log shows `promised: ""`. The turn
ended incomplete, and the conversation saved only "No final answer was
given".

**Fix.** A call is real only when it names a tool lulu has: one registered,
which dispatch would run whether or not this request advertised it (a
deferred tool not loaded yet, a gathering tool the budget refuses, an MCP
tool), or the structured-output finish tool. `tool_recovery.rs` already holds
text to that rule.

- **A broken-call error where no delivered call names a tool lulu has** (a
  name it does not have) means the server took text for a call. The reply's
  text is the answer: the turn finishes, nothing is resent, and the answer is
  saved to the conversation. The delivered call's text goes back where it
  arrived, as lulu's rendering of the parsed call in the tag form
  (`<function=NAME><parameter=KEY>VALUE</parameter></function>`), so the
  sentence reads whole.
- **No call delivered, with text.** Sent again once first: oMLX keeps a broken
  real call's text back, so a preamble and then a malformed real call arrives
  exactly like this. When the resend breaks the same way, the text is the
  answer. (The session's second attempt is this case.)
- **A delivered call that names a tool lulu has.** Resend once, as today. If
  it breaks again and there is text, keep the text and end the turn
  incomplete, as today. A reply with no text is the same.
- **A stream that ends with a call still open** (no error, no
  `finish_reason: tool_calls`, `openai/stream_decoder.rs:216`) is unchanged,
  and never salvaged.

**Where.** The server's error got its own kind (`StreamErrorKind::BrokenCall`),
so a stream that ended with a call open (`Truncated`) is never salvaged. The
decision is made in `iteration.rs` once the stream is read
(`runtime/quoted_call.rs`), so the request ends `Answered` and the run loop
sees a reply that is text alone; `run_loop.rs` only reads both kinds as a
broken call. The call's place in the text is the length of the text when its
start came (`StreamOutcome::tc_text_at`). Where a call was put back, the
rebuilt tags skip `tool_recovery` and the malformed-call nudge. The OpenAI
decoder lets go of the text its thinking splitter holds before it yields the
server's error. `docs/design/weak-model-guards.md` ("Code quoted in an
answer") and `docs/design/engines/omlx.md` say it.

**Test.** The recording is the fixture:

- a provider test decodes it: the text, then the call to `NAME`, then the
  broken-call error;
- bad-model cases: a quoted call to an unknown name gives a finished, saved
  answer with the quote rebuilt; a broken-call error with no call is sent
  again once and is the answer when it comes again; a broken call to a tool
  lulu has (advertised or not) still gets one resend; a plain `Truncated` is
  never salvaged.

> **Reversed by #889.** A stream that ends with a call open (`Truncated`) is no
> longer thrown away whole: the calls that arrived whole are kept and run, and
> the same request is sent again only when the connection dropped with no call
> whole to keep. The server's broken-call error and the quoted-call rule above
> are unchanged. See [weak-model-guards.md](weak-model-guards.md), "A reply cut
> while a call was written".

## 3. A missing file names the file that is there

**What happened.** The model guessed `sdk/agent/src/runtime/mod.rs`,
`turn/mod.rs` and `runtime/turn.rs`. All three were `file not found`. It asked
for the first two again (the repeat guard answered), then ran three `find`
lines to see what exists. That is 8 calls, 6 of them counted by the budget,
for a fact `repo_map` had already listed: the repo puts modules in
`runtime.rs` plus `runtime/`.

**Fix.** When `read` doesn't find `X/mod.rs` and `X.rs` exists, or the reverse,
the error names the file that exists. If nothing like that exists, name the
closest sibling by file name, at most one or two. The hint has to fit
`MAX_ERROR_BYTES`.

**Where.** `capabilities/io/src/tools/read.rs`; there is already a precedent
for the saved-output path.

**Test.** `read.rs` unit tests, plus a bad-model case where the hint is
followed.

## 4. Replace the 24-call budget with a no-progress limit

**What happened.** `GATHERING_BUDGET = 24` (`runtime.rs:468`) counts every
read or search since the last change. The request was a read-only review, so
no change was ever coming and the count could never reset. The 24 calls were
all honest work:

| Calls | Spent on |
|---|---|
| 6 | `AGENTS.md` and five `repo_map` calls |
| 3 | reads of files that don't exist (fix 3) |
| 3 | `find` lines to recover from those |
| 12 | reads of 10 files, 2 of them a second page |

Nothing was read twice. `read` returns the first 100 and last 50 lines of a
large file (`capabilities/io/src/format.rs:15`), so the model asked for lines
101–250 of `tool_recovery.rs` and `tool_dispatch.rs`. The 25th call, lines
101–237 of `tool_result.rs`, was refused. Reading one 600-line file takes
four or five calls, so the budget covers about five files.

Spending the budget also took `read`, `text_search` and `repo_map` out of the
next request (`runtime/iteration.rs:60`). Nothing else in that request
changed, and its first token took 45 s, against 9 s the request before. That
fits oMLX losing its cache and processing the whole context of about 40k
tokens again: the model's template puts the tool list at the front of the
prompt. The failed request recorded no cache figure, so this is inferred from
the timing.

**Why change it.** The budget is there to stop a weak model's runaway loop,
including one that changes its arguments to get past
`REPEATED_TOOL_CALL_LIMIT`. Counting volume stops that loop, but it also stops
honest work, and it assumes every task ends in a change. The context window
is the real limit on how much can be read; shedding and compaction already
handle that.

**Proposed rule.**

- **Progress:** a read of a file, or a line range of one, not seen this turn
  or changed since; a search whose results were not seen this turn; a `bash`
  inspection line whose output is new. Keying on the path, line range and
  content hash means changing the arguments of a re-read doesn't count as
  progress.
- **No progress:** a re-read of unchanged content (whatever the arguments), a
  repeat search with the same results, a missing file, an empty result.
- **Limit:** after N no-progress calls in a row (start at 8, set it with the
  bench), a call that is known to be no progress before it runs is refused.
  Any progress resets the streak, and so does a change.
- **The tools stay offered.** A call for something new still runs after the
  limit, and the prompt cache is kept. If the streak reaches 2N anyway
  (misses and empty searches can't be known beforehand), the gathering tools
  stop being offered, as today.
- **Keep:** the notice, now given at the streak's two-thirds point, and the
  rule that a call past the limit while a gate's refusal waits runs anyway.

Under this rule the session would never have met the limit: its longest
no-progress streak was three.

**Decided 2026-12-05: no backstop on total volume.** A weak model can wander
through new but irrelevant files without ever looping; the window is the
limit on that. When shedding starts to drop this turn's own reads, the model
is told once to answer with what it has.

**Order.** Update the design section first (`weak-model-guards.md`,
"Gathering calls"). Then the code in `run_state.rs`, `tool_calls.rs`,
`iteration.rs` and `runtime.rs`. Then the bench (`lulu-bench`, test model
Nemotron 3.5 Lightning) against today's budget: the runaway cases must still
stop, and a read-only review must finish.

## 5. A guard refusal isn't shown as a failed tool

**What happened.** Three refusals were painted red like failed calls: the two
repeat-guard answers in request 4, and the budget refusal in request 9
(`error_result`, `tool_calls.rs:237`). Their text is written for the model
("make the change you were preparing"), not for the user.

**Fix.**
- Give guard refusals (gathering, and the repeat and redundant-result guards)
  their own outcome in the `turn` reducer: "held by lulu", next to `Denied`
  (`turn/block.rs`, `turn/trace.rs`).
- Frontends show it as a neutral notice with one line written for the user.
  The model's text doesn't change.
- This is one fix in `agent`, so the TUI, ACP and the app all get it.

**Wording.** Under fix 4 the refusal changes anyway: you already have this;
read something new, or answer with what you have. "Make the change you were
preparing" goes. The notice loses "since your last change" on a turn that
has changed nothing.

**Test.** Turn reducer tests for the new outcome, and the app/TUI snapshots
that cover a refused call.

**Done.** `agent::Held` (four kinds, eight since) rides on `ToolEnd`; the
reducer's `ToolStatus::Held` and `NodeStatus::Held` show it in the TUI, ACP
(`completed`) and the app, and the trace record keeps it additively. The
redundant-result guard is not held (the call ran). The weak-model gates'
refusals (read before edit, the test-file rule, the package check, the guide
guard) followed as four more kinds through `ToolGate::hold`. See
`weak-model-guards.md`, "A call lulu held is shown as held".

## 6. The turn after an unfinished one

**What happened.** Turn 2 followed an incomplete turn, so it ran as a
recovery (`conversation/recovery.rs`, `run_loop.rs:129`): the model saw a
journal note and the old question restated, not the report, and its first
request required a tool call. The new message was an unrelated one-liner.

The turn was cancelled during thinking, before any call. The thinking shows
what the model was doing: looking through its context for a session id,
finding none, and starting to guess ("typically a UUID or identifier").

With fix 2 the first turn would have finished, and none of this would have
run. Three things were still worth deciding.

**Decided 2026-12-05.**

- **The session id goes in the workspace context.** Nothing the model sees
  carries it today, so the question can only be answered by guessing. One
  line in `capability-workspace-context`. It doesn't change within a session,
  so the prompt cache is not affected.
- **The call is required only when the new message continues the old one**
  ("continue", "go on", an empty retry). Otherwise the choice is `Auto`, with
  the note still shown. Recovery today resumes the old turn "whatever its
  words"; for an unrelated question that is the wrong start. The session
  doesn't show it causing harm: the turn was cancelled before the call.
- **The text that was on screen stays out.** Recovery leaves the old attempt
  out on purpose: a small model copies its own stalled text. Here the attempt
  was a report the user had read, and fix 2 is what keeps it. A turn that
  ends incomplete after fix 2 really is unfinished.

**Where.** `capabilities/workspace-context`, `sdk/agent/src/conversation/recovery.rs`,
`run_loop.rs:129`, `docs/design/weak-model-guards.md` ("Stopped streams").

**Test.** The workspace-context block carries the session id; a recovery turn
whose message doesn't continue the old one is sent with `Auto`, and one that
does is sent with a required call.

## 7. Log noise on every start

None of these broke the session. They bury the warnings that matter.

| Line | Cause | Fix |
|---|---|---|
| `BatchSpanProcessor.ExportError … 403`, 61 today | `telemetry.endpoint` `http://127.0.0.1:5000/v1/traces` refuses every export | Config: turn off telemetry, or start the collector. Code (`sdk/telemetry`): after the first failure, log once and back off. |
| rmcp `worker quit with fatal … 127.0.0.1:7341` | MCP `http-server` in config, nothing listening | Config: remove or start it. Code: one warning naming the server, not an rmcp ERROR. |
| `connect error for [::1]:8000` before every model call | `base_url` is `localhost`; oMLX listens on IPv4 only | Config: `127.0.0.1:8000`. |
| `slot web-search … web-search-exa … slot left unfilled` | Stale config: web search is a plugin now (`lulu-exa`), there's no `web-search-exa` capability | Config: remove `capabilities.web-search-exa` and `capability_slots.web-search`. Code: name the stale capability in the warning. |
| `skipping unreadable skill ~/.codex/skills/.system` | A folder with no `SKILL.md` is warned about on every discovery | `capabilities/skills/src/discovery.rs:399`: a folder with no `SKILL.md` isn't a skill; log at debug. |
| 19k log lines a day | `logger.level: trace` | Config choice; `info` is enough outside debugging. |

## Small

- A `read` that returned 150 lines of a 423-line file shows as "423 lines" on
  its row, the same as a whole read. The row should say what the model got.

## Not in this plan

- Model quality: the path guessing is the model's. Fix 3 makes lulu more
  forgiving of it.
- Reading a thousand files for one answer can't happen in one window under
  any budget. It needs a split-and-summarise approach (tool-less side agents
  per area, then an answer from the summaries). That is a design of its own,
  and comes after fix 4.
