# GUIDELINES.md

`LULU - Local Coding Agent` (`lulu`) is a local, offline-first coding agent
written in Rust. One flat agent runs a tool-using model loop, and functionality
is plugged in as **capabilities**. The core loop must work with no network;
networked features degrade gracefully and never block the offline path.

This file captures only what the code and `cargo`/`clippy` cannot tell you.
For generic Rust idioms, defer to standard references or whatever Rust guidance
your tooling provides; **the rules here win on any conflict.**

## Commands

Run the full gate before claiming a change is done or pushing:

```
just verify     # = fmt-check + lint + test  (this is the CI gate)
```

Individually:
- `just fmt` - format (`cargo fmt --all`); `just fmt-check` is the CI check.
- `just lint` - the clippy gate (`cargo lint`, the single source of truth for clippy).
- `just test` - `cargo test --workspace` (CI also runs `--all-features`).
- `cargo run -p lulu` - run the agent (the `lulu` binary lives in `crates/cli`).

Edition 2021, resolver 2, **MSRV 1.95** (`clippy.toml`) - do not use newer APIs.

## Architecture

Cargo workspace under `crates/`. The seam to understand first is
**agent -> capabilities**:

- `model` - provider-agnostic abstraction (`Model` trait, `Message`/`Part`/`Tool`, streaming). No vendor code.
- `providers` - the only two backends: **`anthropic` + `openai`** (each with a `base_url` override, so local models run through OpenAI-compatible endpoints such as Ollama, llama.cpp, and vLLM). `InstrumentedModel` adds telemetry at resolve time.
- `agent` - the run loop. `runtime.rs` = `Agent`/`AgentBuilder` + `run_loop` (turn loop, tool dispatch, structured-output repair); `bundle.rs` assembles agent + capabilities.
- `engine` - turn orchestration (`AgentTurn`) driving `agent` per turn.
- `capabilities-core` - the `Capability` trait, lifecycle hooks, the `Slot` exclusivity mechanism, `CapabilityContext`, the global registry. **Must not depend on `agent`.**
- `capability-*` - pluggable features: `permission` (`Slot("approval")`, the gate authority), `io` (`Slot("io")` - local FS/shell backend; also hosts the search engines), `code` (thin repo_map/ast_search surface over `io`), `browser`, `web-search-{ddg,exa,tavily}` (`Slot("web")` - one search backend active; pick in `/capabilities`), `web-fetch`, `thinking`, `compaction`, `redaction`, `session-context`, `vision`, `skills`, `mcp`, `tool-search`, `grounding`.
- `cli` - the `lulu` TUI (ratatui/crossterm); `main.rs` registers every capability.
- `tool-macro` - the `#[tool]` proc macro. `telemetry` - OTLP -> MLflow tracing.

## Conventions

- **Add features as capabilities, not as agent edits.** A feature = a `capability-*` crate impl'ing `Capability`; expose tools via the `#[tool]` macro + `Tool::typed`; register it in `crates/cli/src/main.rs`. Permission and compaction are themselves capabilities - follow that pattern.
- **`#[tool]` crates need `serde_json` as a real dependency** - macro expansion uses it even when grep/`machete` only sees test use. Never move it to dev-deps.
- **An enum is the single source of truth for its variants.** No parallel `const` arrays of an enum's values - make the enum authoritative (`ALL`, `as_str`) and key tables by the variant, not magic strings.
- **Provider/tool identity variants are canonical.** Use `model::Provider` and `capabilities_core::ToolIdentity`; key logic on variants, never raw strings.
- **Tool gates run in run-loop phases:** `before_tool` (pure: no prompts, no network) -> `before_tool_interactive` -> `before_tool_egress`. Network-backed checks belong in egress; phase order is control-flow-enforced, not registration order.
- **The agent is a pure appender of turn history.** Only mutate the current turn's tail; never mutate the caller-supplied prefix. The system prompt is injected per-request and never stored in history. The engine records durable cross-turn history as reconstructed user/final-assistant pairs, without tool calls/results.
- **Per-session capability state lives in `SessionState` via `CapabilityContext`.** It resets on `NewSession` and `LoadSession`; process statics are only for live-switch UI knobs (permission mode, thinking level).
- **Context-budget thresholds come from `capabilities_core::BudgetLadder`.** Never introduce a free-standing fraction constant.
- **Capabilities own their config defaults** (`Capability::default_config`); boot materializes the **global** doc only - never write project-scoped keys back.
- **The structured-output path (`Agent<D, O>`, `_return_output`, the repair ladder) is intentional foundation, not dead code** - exercised only by tests today. Do not delete it as "unused."
- **Decompose by responsibility, not by line count.** The smell is a giant *method* (we split the ~985-line `run_loop`), not a long file. Treat ~500 *production* lines as a soft review trigger; co-located `#[cfg(test)]` modules do not count against it.

## Boundaries

- **No `unsafe`.** `unsafe_code = "forbid"` workspace-wide; there is zero `unsafe` today. Generic unsafe/FFI guidance does not apply to this repo.
- **Only `anthropic` + `openai` providers.** Do not reintroduce other vendor names or local-engine shortcut tables - they were deliberately removed.
- **Do not re-enable the disabled clippy lints.** `too_many_lines` is intentionally `allow`ed in `Cargo.toml` (large render/handler fns are clearer in one place), as are the other documented per-lint opt-outs. Change them only with a reason.
- **`dbg!` / `unimplemented!` / `mem::forget` are `deny`.** `unwrap`/`expect`/`panic` are `warn` in production (idiomatic in tests). Prefer `Result` + `?`; gate a deliberate panic behind `#[allow(clippy::expect_used, reason = "...")]`.
- **tokio features are enumerated, not `full`.** Need a new module? Add its feature to `[workspace.dependencies].tokio`; do not switch to `full`.
- **Permission is fail-safe, never fail-open.** A tool's empty/zero result is never proof of "absence." The CLI's `!cmd` bang-shell is the user's own action - it runs without an approval gate; do not add one.
- **Redaction is mandatory and final.** `capability-redaction` runs as a serialization-boundary pass over fully assembled requests; never move it back into a peer `before_request` hook. The `agent` -> `capability-redaction` dependency is deliberate.
- **All workspace file traversal goes through `capabilities_core::workspace_fs`.** Never hand-roll symlink handling.

## More Detail

- Agent system prompt + instruction blocks: `crates/agent/src/prompts/SYSTEM_INSTRUCTIONS.md`.
- When an agent gets a convention wrong, add the correction here.
