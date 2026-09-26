# CLAUDE.md

## Architecture in ten lines

1. `lulu` is a local, offline-first coding agent: a Rust Cargo workspace in `clients/`, `sdk/` and `capabilities/`.
2. `model` is the provider-agnostic model interface; `providers` holds the `anthropic` and `openai` HTTP backends.
3. `agent` drives turns: `session` (ops in, events out), `conversation`, `bundle`, and `runtime` (the run loop).
4. Features are capabilities (`capability-*` crates implementing `Capability` from `capabilities-core`); reasoning effort and the profile are SDK settings.
5. `capabilities-core` also holds the context budget (`BudgetLadder`) and the shedding of old tool output.
6. `capability-memory` owns sessions: ids, transcripts, and every session path on disk.
7. `capability-compaction` compacts a long conversation in memory's store as it nears the context window.
8. `capability-permission` gates tool calls; `capability-io` is the local file system and shell backend.
9. `capability-workspace-context` injects the date, working directory, git branch, languages, and this file plus the guide it names into each request.
10. `cli` is the `lulu` terminal UI and registers every capability; `acp` serves editors over the Agent Client Protocol.

Project instructions are centralized in `GUIDELINES.md`.

Before making changes, read and follow `GUIDELINES.md`. It is the authoritative
guide for this repository.
