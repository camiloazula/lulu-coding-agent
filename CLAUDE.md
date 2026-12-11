# CLAUDE.md

## Architecture in ten lines

1. `lulu` is a local, offline-first coding agent: a Rust Cargo workspace in `clients/`, `sdk/` and `capabilities/`.
2. `model` is the provider-agnostic model interface; `providers` holds the `anthropic` and `openai` HTTP backends.
3. `agent` drives turns: `session` (ops in, events out), `conversation`, `bundle`, and `runtime` (the run loop); `turn` is the one reducer every frontend shows a turn through, and what two frontends share (typed text, provider and key operations, the question, shell and aside behaviour) lives in `agent`, never in a client.
4. Features are capabilities (`capability-*` crates implementing `Capability` from `capabilities-core`); reasoning effort and the profile are SDK settings.
5. `capabilities-core` also holds the context budget (`WindowPlan`) and the shedding of old tool output.
6. `capability-memory` owns sessions: ids, transcripts, and every session path on disk.
7. `capability-compaction` compacts a long conversation in memory's store as it nears the context window.
8. `capability-permission` gates tool calls; `capability-io` is the local file system and shell backend.
9. `capability-workspace-context` adds the date, session id, working directory and git branch to each request, and names the profile's guide file (this one) without inlining it.
10. `cli` is the `lulu` terminal UI, `acp` serves editors over the Agent Client Protocol, and `app` is the desktop window (GPUI) on `sdk/` and `capabilities/` only; `just verify` is the one gate and builds the whole workspace, `app` included, with the one Rust `rust-toolchain.toml` pins.

## Before you change code

- Read `GUIDELINES.md`: every rule, with a link to its detail in `docs/design/` where it has more. Its rules win on any conflict.
- Read `docs/glossary.md` for what each word means: one word, one meaning, and the type that carries it.
- Read `CONTRIBUTING.md` before you run the gates or open a pull request: how to build, test and submit, and the only place the gates are described.
