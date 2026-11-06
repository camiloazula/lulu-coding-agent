# Roadmap: context rot

**Finished 2026-11-06.** Milestone 19 and epic #680 are closed. Every ticket
below merged after `just verify` on its exact merge into main:

| Ticket | Issue | PR |
|---|---|---|
| 1. Display-only result fields | #672 | #671 |
| 2. `read` numbers lines as `N:` | #673 | #681 |
| 3. Bulk results as text lines, in compact JSON | #674 | #685 |
| 4. Thinking is not replayed | #675 | #690 |
| 5. Poison-aware shedding and a retry guard | #676 | #683 |
| 6. The tail says nothing the request already says | #677 | #687 |
| 7. Static trims | #678 | #684 |
| 8. The request size is a test | #679 | #682 |
| 9. An attention budget under the window | #688 | measured, nothing to change |
| 10. Line numbers only where they are used | #689 | measured, every line stays numbered |

Tickets 9 and 10 were the "Left for later" items below; their benches are in
`docs/design/engines.md` ("A window under the model's limit", "Every line
numbered"). What the milestone left behind is in `docs/backlog.md`, "Left by
the context-rot roadmap".


A model does not answer better with more context; past a point it answers
worse, and a small local model reaches that point early. This roadmap takes
out of every request what the model has no use for, and what misleads it:
a copy of a file it already has, a hash nobody checks, its own stale
reasoning, a result that a later edit made wrong, the same fact said twice.
The window is not the budget; the model's attention is.

Measured 2026-11-06 on the request `lulu` sends: the real binary, one-shot,
against the loopback fake (`clients/cli/tests/common/fake_openai.rs`), with
every request body recorded; tokens counted by oMLX's
`/v1/messages/count_tokens` on Nemotron 3.5 Lightning 30B-A3B (the test
model), the empty-message base subtracted. The measurement is repeatable:
ticket 8 makes it a test.

## What a request costs today

The static part, sent on every request of every turn:

| Part | Bytes | Tokens |
|---|---|---|
| System prompt (identity, workflow, tool results, rules) | 3,200 | 770 |
| Workspace block (date, folder, branch) | 136 | 68 |
| Tool-search note (12 hidden tools, one line each) | 1,348 | 306 |
| Eight tool schemas, as the chat template renders them | 5,779 | 1,830 |
| **Static floor** | | **~3,000** |

What the turn adds, on a 267-line Rust file (9,886 bytes, 2,315 tokens raw):

| Result | As sent today | Smallest form measured | Factor |
|---|---|---|---|
| `read` of the file | 4,183 | 3,298 (header + `N:` lines) | 1.3× |
| `edit` of one line in it | 5,496 (file before and after) | 82 (no copies, no hash) | **67×** |
| `repo_map`, 400 symbols | 12,742 (pretty JSON) | 3,444 (`file: name:line, …`) | 3.7× |
| `text_search`, 60 hits | 3,025 (pretty JSON) | 1,793 (`file:line: text`) | 1.7× |
| `bash`, 200 lines of build output | 6,144 | 5,874 (`exit=0` + text) | 1.05× |

Where a `read` goes: raw 2,315; `   1: ` line numbers +1,370 (the padding
spaces are tokens); JSON escaping and the envelope +500; `sha256` +50.

What else a turn carries that the model cannot use well:

- Every step's **thinking** is re-sent as `<thinking>…</thinking>` text on the
  OpenAI transport while reasoning is on (`sdk/providers/src/openai/request.rs`),
  so a 12-step turn of a reasoning model carries eleven stale chains of
  thought, in a tag the model never writes.
- A **`read` of a file the turn then edited** stays in history as it was
  read: the model copies `old_str` from lines that no longer exist.
- A **failed call's full error body** stays; the third slightly-varied
  failing `edit` of the same file adds its third.
- The tail says **"Latest user request: …"** under the very message it
  repeats, on the first request of every turn; the recall block lists a spill
  whose marker is still in the result above it.
- The shedder drops the **oldest** result first, whatever it was: a fresh
  `read` of the file about to be edited goes before an old failed `bash`.

## Tickets

Milestone 19, epic #680. Each ticket is one PR; a change to what the model is sent
updates the golden schemas (`UPDATE_GOLDEN=1`) and the measurement of
ticket 8.

1. **A result's display-only fields never reach the model.** (#672) `write` and
   `edit` return the file before and after for the frontends' diff; the model
   gets the envelope without them. `#[tool(display_only(before, after,
   truncated))]` declares the keys (`ToolDef::display_only`); the run loop
   sends the frontends the whole result (`RunEvent::ToolEnd`) and puts the
   result without those keys in history. A capture cut no longer makes the
   envelope `truncated` (the model would re-read a file whose edit is
   complete). `sha256` goes from `read`, `write` and `edit`: nothing reads
   it, and its description told the model to keep it. *Done when:* the
   bad-model suite shows the edit's `before`/`after` in the frontend's event
   and not in the model's result; an edit costs the model under 100 tokens.
2. **`read` numbers lines as `N:`.** (#673) The `{:4}: ` padding costs a token a
   space. `edit`'s description and the io prompt say `N:`; the frontends
   render the excerpt as text, so nothing else changes. *Done when:* the
   267-line read measures ~3,300 tokens as a plain excerpt (today 3,685 for
   the numbered text alone), and the detail tests use the new form.
3. **Bulk results as text lines, not nested JSON.** (#674) `repo_map` renders its
   map as `file: name:line, …` rows in one string field; `text_search` and
   `ast_search` render hits as `file:line: text` lines; every envelope the
   model reads is compact JSON, and the pretty form is written to the spill
   file only (`ToolResponse::to_json` keeps pretty for the file; the body
   the model gets is `to_string`). `bash` loses `key_lines` (they repeat
   lines of `output`). *Done when:* the repo map of `sdk/agent/src` reaches
   the model whole (today it folds to directories at 4,000 pretty chars),
   under 4,000 tokens; 60 hits cost under 2,000.
4. **Thinking is not replayed across the steps of a turn.** (#675) On the OpenAI
   transport, only the newest assistant message keeps its `Thinking` part
   in the request working copy; older steps' thinking is dropped before
   encoding (the durable history already keeps none). The Anthropic
   transport is unchanged (it requires the blocks). *Done when:*
   `just promptbench` on Nemotron 3.5 Lightning and Qwen3.8 Distill at
   `context_window` 24576, 4 runs a side, passes as often with the replay
   off as on, recorded in `docs/design/engines.md`; if it does not, the
   setting `thinking_replay: all | last | none` keeps `all` the default and
   the measurement says why. *Built as `none`:* no step's thinking is sent,
   the newest's included, which saved the most and kept the prompt cache
   (`docs/design/engines.md`, "Thinking is not replayed").
5. **Poison-aware shedding and a retry guard.** (#676) (a) A `read` result of a
   path the turn later wrote or edited is stubbed at once:
   `[superseded: a.rs changed after this read (step N); read it again before
   quoting or editing it]`. (b) When shedding is needed, error results and
   superseded reads go first, then the oldest. (c) An `error` result older
   than the newest is cut to its `code` and `summary`. (d) The retry guard:
   a third consecutive failed `edit` or `write` of the same path with no
   `read` of it in between is refused (`error`: `read a.rs before editing it
   again: your last two edits of it failed`), the same way a repeated call
   is; a `read` of the path lifts it. *Done when:* the bad-model suite pins
   each of the four, and `weak-model-guards.md` records them.
6. **The tail says nothing the request already says.** (#677) The task-state block
   omits `Latest user request` when the request is this run's (it stays after
   a resume); the spill block omits a spill whose marker is still in a result
   of the request; the work ledger is unchanged. *Done when:* the first
   request of a turn has no `# Current task state` block, and a test in the
   memory capability pins both omissions.
7. **Static trims.** (#678) `history_lookup` is `deferred` (recall already surfaces
   the task state; the note still names it); the tool-search note groups a
   capability's tools on one line (`browser_navigate, browser_snapshot, …:
   control Chrome`); `repo_map`'s and `bash`'s descriptions lose their second
   sentence; `search_tools`'s field description loses its line breaks.
   *Done when:* the static floor is under 2,600 tokens on Nemotron.
8. **The request size is a test.** (#679) `clients/cli/tests/request_size.rs`
   assembles the default request against the loopback fake, as this
   measurement did, and pins the static floor in bytes (system prompt, tool
   schemas, note) with a margin, so a change that grows it shows in review;
   `just request-size` runs the same with a live engine's count endpoint
   (`PROMPTBENCH_BASE_URL`) and prints the token table above. *Done when:*
   the test runs in `just verify` and the recipe prints the table.

## Left for later

Both items here became tickets 9 and 10 and were measured (see the table at
the top). Neither asked for a change: on Nemotron 3.5 Lightning a 32k window
passed the `wide` task as often as a 128k one, and numbering only every
tenth line cost exact `file:line` citations (2 of 4 `cite` runs wrong).
