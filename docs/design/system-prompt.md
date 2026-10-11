# The system prompt

## Each fact is stated once, in the section that owns it

- `sdk/agent/src/prompts/SYSTEM_PROMPT.md` is the identity.
- `SYSTEM_INSTRUCTIONS.md` is the Workflow (Inspect, Modify, Test, Report) and
  the Rules, and names no tool.
- A capability's `Capability::instructions()` returns text for the
  `WorkflowStep` where its tools are used, so a capability that is off leaves
  nothing behind. Each capability's guidance sits in its own `prompts/` folder.
- Facts about the workspace go in the workspace block. The project guide is
  named, never inlined.
- Lists that change go in the tool-search note, the skills index or the tail.

`sdk/agent/src/system_prompt.rs` pins it.

## A request keeps its start

Same-all-turn text goes in the system prompt (`append_system_context`). What
changes goes at the end (`append_tail_context`). Engines cache the start of a
request, so a block that moves is evaluated again on every request.
