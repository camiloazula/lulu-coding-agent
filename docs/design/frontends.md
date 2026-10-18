# Frontends and their test harnesses

## Every frontend shows a turn the same way

There are four frontends: the TUI, ACP, one-shot mode and the app. They do not
each apply the rules of a turn: they all feed the same `AgentEvent`s to one
reducer, `agent::turn::Transcript` (`sdk/agent/src/turn`), and draw or send
what it holds. A block (`agent::turn::Block`) has no colour, glyph, width or
key in it, and the words it says come from `agent::present`.

**The rules live once, in the reducer, with their tests there:**

- A turn is a unit: `begin(message)` opens one, `finish` closes it, and
  `Transcript::turns()` groups the blocks under it with what a done turn says
  of itself (the answer's first sentence, or the problem's title when it ended
  in one; its steps, `+A −D` and time). The TUI, ACP and one-shot read the flat
  stream of blocks; the app reads the turns.
- A rejected draft (`DraftRejected`) is never the answer. Its text becomes one
  `RejectedDraft` block. How far it reaches is decided by counting the answer
  text streamed since the last tool call (the event says so), never by which
  blocks a client happened to take: a settled step, a thought, a notice or a
  row between the pieces is passed over, and only a block that closes part of
  a turn (the message, the footer, a problem) stops it. With
  `draft_solid_bytes` only the end of that text is the draft; a rejection of
  the whole reply takes the earlier part too. The reply `/copy` holds is only
  what the run keeps. A repeating reply is cut by the bytes the event names
  when all of its text is still waiting, by non-whitespace bytes when a client
  took (and trimmed) part of it.
- An incomplete turn's words are narration, not the answer: the same count
  (`take_narration`) finds them, the problem block stands in their place, the
  reply is empty, and `enter` resumes the turn unless that was the second
  strike.
- A step that never gets its own end is settled once, in start order, with the
  words for it: denied by you, stopped before it finished, ended without a
  result. A call announced by its permission request counts from the request
  and settles among the started ones. A start or an end that arrives for a
  settled call changes nothing. A turn never ends with a step running:
  `finish` settles it as stopped (a `TurnIdle` before `Done`, or one that ends a
  permission wait).
- When the agent goes away mid-turn (no terminal event) the steps stop and the
  agent being gone is the problem. A client that holds the answer back until
  it is judged (ACP, one-shot) sends none of it, nor the thoughts and notices
  behind it (`Transcript::abandon`); the TUI keeps what it already shows.
- A failed run offers to try again; a session-layer failure and a turn you
  stopped offer nothing. A stop closes the turn with how long it ran.
- Three or more settled reads (or searches) in a row fold into one block.
- The live line's word is the last event that proves it (`Phase`); nothing is
  guessed from timing or counts.
- The footer is token counts and time, present only when there is something to
  say; notices (a compaction, a cut, a repeating reply) are blocks in order
  with the text around them.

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
  holds which steps exist, what a step opens on (`Content`), `step N of M`,
  stepping, the search (`Search`, `occurrences`) and the text `y` copies; each
  frontend draws the content and searches the rows it draws.

## Harnesses to extend before mocking a neighbour

- The ACP server is tested over the wire
  (`clients/acp/src/protocol_tests.rs`: a scripted agent behind the real
  handlers) and end to end (`clients/cli/tests/acp_stdio.rs`: `lulu acp` on
  stdio against a loopback fake OpenAI server).
- The fetch path is tested against a loopback fixture. Only the SSRF gate's
  test-only loopback allowance is relaxed.
- The TUI is tested by drawing into a buffer (`panels/render_tests.rs`,
  `Frame::for_test`).
- The turn reducer is tested without a client: events in, blocks out
  (`sdk/agent/src/turn/tests`).

## The TUI spec

The TUI follows [tui.md](tui.md), which names where colours, glyphs, formats and
keys come from. Panels are `panels/sheet` sheets that never read keys, edit,
scroll or set the cursor. Changing what the TUI draws updates `tui.md` and its
goldens (`render_tests/screens_tests.rs`). Changing what ACP sends updates
[acp.md](acp.md).
