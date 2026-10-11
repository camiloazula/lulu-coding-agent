# AGENTS.md

## Architecture in ten lines

1. `lulu` is a local, offline-first coding agent: a Rust Cargo workspace in `clients/`, `sdk/` and `capabilities/`.
2. `model` is the provider-agnostic model interface; `providers` holds the `anthropic` and `openai` HTTP backends.
3. `agent` drives turns: `session` (ops in, events out), `conversation`, `bundle`, and `runtime` (the run loop).
4. Features are capabilities (`capability-*` crates implementing `Capability` from `capabilities-core`); reasoning effort and the profile are SDK settings.
5. `capabilities-core` also holds the context budget (`WindowPlan`) and the shedding of old tool output.
6. `capability-memory` owns sessions: ids, transcripts, and every session path on disk.
7. `capability-compaction` compacts a long conversation in memory's store as it nears the context window.
8. `capability-permission` gates tool calls; `capability-io` is the local file system and shell backend.
9. `capability-workspace-context` adds the date, working directory and git branch to each request, and names the profile's guide file (this one) without inlining it.
10. `cli` is the `lulu` terminal UI and registers every capability; `acp` serves editors over the Agent Client Protocol.

## Before you change code

- Read `GUIDELINES.md`: the rules, each with a link to its detail in `docs/design/`. Its rules win on any conflict.
- Read `CONTRIBUTING.md` before you run the gates or open a pull request: how to build, test and submit, and the only place the gates are described.
