# Frontends and their test harnesses

## Every frontend shows a turn the same way

The TUI, ACP and one-shot mode apply the same rules to the same `AgentEvent`s.
A change lands in all three in one PR, with a test in each:

- the TUI: `clients/cli/src/events/agent_events.rs`
- ACP: `clients/acp/src/protocol_tests.rs`
- one-shot: the tests in `clients/cli/src/main.rs`

A rejected draft (`DraftRejected`) is never shown as the answer:

- the TUI collapses it to a `↻` row;
- ACP holds answer text until its segment ends and sends the draft as a
  thought;
- one-shot keeps it off stdout.

Nor is an incomplete turn's narration. All three show `TurnIncomplete`'s words
(the TUI's `▲` state, an ACP message, a one-shot error), and run `/retry` as
`AgentOp::Retry`.

## Harnesses to extend before mocking a neighbour

- The ACP server is tested over the wire
  (`clients/acp/src/protocol_tests.rs`: a scripted agent behind the real
  handlers) and end to end (`clients/cli/tests/acp_stdio.rs`: `lulu acp` on
  stdio against a loopback fake OpenAI server).
- The fetch path is tested against a loopback fixture. Only the SSRF gate's
  test-only loopback allowance is relaxed.
- The TUI is tested by drawing into a buffer (`panels/render_tests.rs`,
  `Frame::for_test`).

## The TUI spec

The TUI follows [tui.md](tui.md), which names where colours, glyphs, formats and
keys come from. Panels are `panels/sheet` sheets that never read keys, edit,
scroll or set the cursor. Changing what the TUI draws updates `tui.md` and its
goldens (`render_tests/screens_tests.rs`). Changing what ACP sends updates
[acp.md](acp.md).
