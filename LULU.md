# LULU.md

Project guide for the **lulu** agent. (This is lulu's own file — lulu reads
`LULU.md`, never another tool's project-memory file.)

## What lulu is

**lulu is a local, offline-first coding agent written in Rust.** It is an
application you *run* (a terminal TUI), not a library/SDK you import. One flat
agent runs a tool-using model loop; functionality is plugged in as
**capabilities**. The core loop must work with **no network** — networked
features degrade gracefully and never block the offline path.

## Architecture

- **Agent → capabilities** is the seam. A feature = a `capability-*` crate
  implementing the `Capability` trait (lifecycle hooks: before_turn/after_turn,
  before_request, before_tool/after_tool, before_finish, compactor). Add features
  as capabilities, not as agent edits.
- **Providers: only `anthropic` + `openai`** (each with a `base_url` override, so
  local models run via OpenAI-compatible endpoints — Ollama / llama.cpp / vLLM).
  No other vendor backends.
- Key crates: `model` (Model trait, types), `providers`, `agent` (run loop),
  `engine` (per-turn orchestration), `capabilities-core` (Capability trait,
  hooks, registry), `capability-*` (io, code, permission, thinking, compaction,
  redaction, session-context, grounding, vision, web-search-ddg, web-fetch,
  tool-search, browser), `cli` (the `lulu` TUI binary), `tool-macro`, `telemetry`.

## Run & verify

- Run: `cargo run -p lulu`
- Gate before claiming a change is done: `just verify` (= fmt-check + clippy
  `-D warnings` + test). Individually: `just fmt`, `just lint`, `just test`.
- Edition 2021, resolver 2, MSRV 1.95.

## Conventions

- **No `unsafe`** (`unsafe_code = "forbid"` workspace-wide).
- An **enum is the single source of truth** for its variants — no parallel const
  arrays of an enum's values.
- The agent is a **pure appender of history** — only push new turns; never mutate
  the prefix.
- **tokio features are enumerated**, never `full`.
- Permission is **fail-safe, never fail-open**.
