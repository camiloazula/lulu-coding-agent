# LULU - Local Coding Agent

`LULU - Local Coding Agent` (`lulu`) is a local, offline-first coding agent for
your terminal. It is a Rust TUI you run inside a workspace: one flat model loop
drives a set of explicit capabilities for reading code, editing files, running
commands, searching, fetching, browser control, MCP tools, skills, context
management, and safety checks.

The design goal is simple: keep the agent's execution environment local and
auditable, make network-backed features optional capabilities, and let users
choose either cloud providers or local/proxied model endpoints without changing
the core agent.

## Why LULU

- **Local-first execution.** Workspace IO, shell execution, logs, sessions, and
  tool orchestration happen on your machine.
- **Capability-based architecture.** Features are loaded as capabilities, not
  hard-coded into the agent loop. You can inspect and toggle most of them from
  `/capabilities`.
- **Permission-aware tools.** File edits, shell commands, browser actions, MCP
  calls, and other sensitive operations pass through a fail-safe approval gate.
- **Cloud or local models.** LULU supports Anthropic and OpenAI provider
  protocols, with `base_url` overrides for local or proxied compatible
  endpoints.
- **Designed for long coding sessions.** Session context, execution history,
  grounding checks, compaction, and deferred tool loading keep the model focused
  without hiding what happened.

## Capabilities

Capabilities are the main extension point. Slot capabilities are mutually
exclusive backends for a role, while open capabilities can be enabled together.

| Capability | What it does | Notes |
| --- | --- | --- |
| `permission` | Approval gate for file edits, shell commands, and sensitive tools. | Locked approval slot; configure with `/permissions`. |
| `io-local` | Reads, writes, edits files, runs shell commands, and searches text. | Workspace-aware local IO slot. |
| `code` | Builds repo maps, performs AST search, and detects languages. | Structural code understanding on top of local files. |
| `grounding` | Tracks tool observations and rejects unverified final claims. | Helps prevent "I did X" answers when X was not observed. |
| `redaction` | Scrubs common secrets from tool results and model-bound requests. | Mandatory serialization-boundary safety pass. |
| `session-context` | Injects workspace/session context and exposes history lookup. | Helps the agent recover prior commands, failures, and touched files. |
| `compaction` | Summarizes long conversations when context grows. | Available through `/compact`. |
| `thinking` | Applies per-provider reasoning effort controls. | Configure per provider from the TUI. |
| `tool-search` | Keeps deferred tools hidden until the model asks for them. | Reduces the active tool surface. |
| `web-search-ddg` | DuckDuckGo search backend. | Default `web-search` slot candidate. |
| `web-search-exa` | Exa search backend. | Requires an Exa API key. |
| `web-search-tavily` | Tavily search backend. | Requires a Tavily API key. |
| `web-fetch-direct` | Fetches HTTP/HTTPS URLs. | Separate `web-fetch` slot. |
| `browser` | Drives a local Chrome instance for navigation, snapshots, clicks, typing, and screenshots. | Deferred tools; configure with `/browser`. |
| `skills` | Loads trusted Agent Skills from configured skill roots. | Manage with `/skills`. |
| `mcp` | Connects configured Model Context Protocol servers. | Manage servers with `/mcp`; untrusted tools still require approval. |
| `vision` | Registers an image-description tool surface. | Placeholder today: multimodal image analysis is not wired yet. |

## TUI workflow

Start `lulu` in a repository and drive it from the terminal. Common slash
surfaces include:

| Command | Purpose |
| --- | --- |
| `/model` | Pick a provider/model, configure API keys, base URLs, and model settings. |
| `/capabilities` | Enable capabilities and choose slot backends. |
| `/permissions` | Change the approval mode. |
| `/mcp` | Add, reload, disconnect, and inspect MCP servers. |
| `/skills` | Trust, untrust, reload, and inspect Agent Skills. |
| `/context` | Inspect current context-window usage. |
| `/compact` | Request conversation compaction. |
| `/doctor` | Run a local configuration check without contacting the endpoint. |

The CLI also supports one-shot use:

```sh
lulu --one-shot "summarize this repository"
```

## Providers And Local Models

LULU intentionally supports only two provider names: `anthropic` and `openai`.
That keeps provider identity predictable while still supporting local and
proxied endpoints through `base_url`.

- Use Anthropic cloud with `anthropic:<model>`.
- Use OpenAI cloud with `openai:<model>`.
- Use local OpenAI-compatible servers such as Ollama, llama.cpp, or vLLM through
  the `openai` provider plus a custom `base_url`.
- Use Anthropic-compatible proxies through the `anthropic` provider plus a
  custom `base_url`.

The recommended setup path is the TUI:

1. Run `lulu`.
2. Open `/model`.
3. Pick `openai` or `anthropic`.
4. Edit the provider API key and optional `base_url`.
5. Choose the model to use.

For a local OpenAI-compatible server, use the `openai` provider, set its
`base_url` in `/model`, and enter whatever API key value the server expects.
Environment variables and direct config-file edits are supported for automation,
but the normal setup flow is through the TUI.

## Install

Requires Rust 1.95 or newer.

```sh
cargo install --locked --git https://github.com/nakedcity/lulu-coding-agent lulu
```

## Quickstart

Run the TUI, then configure the model and provider from inside LULU.

```sh
lulu
```

Inside the TUI:

1. Open `/model` to pick a provider and model.
2. Edit the provider API key and optional `base_url`.
3. Run `/doctor` to check the local configuration.
4. Use `/capabilities` to inspect or tune the active capability set.

For scripts and CI, `lulu` also supports `ANTHROPIC_API_KEY`, `OPENAI_API_KEY`,
and direct config-file management, but those are not the primary user flow.

## Privacy And Telemetry

By default, no telemetry leaves your machine. LULU writes local logs under
`~/.lulu/logs/`.

Data leaves the machine only when you configure an OTLP telemetry endpoint or
when you choose a model/search/MCP/browser endpoint that sends data to an
external service. The redaction capability scrubs common secret patterns before
model requests are serialized, but it is not a substitute for reviewing what
you ask an autonomous agent to read, edit, or execute.

## Documentation

Architecture and repository conventions live in [GUIDELINES.md](GUIDELINES.md).
Contribution and build/test instructions are in
[CONTRIBUTING.md](CONTRIBUTING.md). Security reporting instructions are in
[SECURITY.md](SECURITY.md).

## Disclaimer

This software is provided "AS IS", without warranty of any kind. The author is
not responsible for any damage, data loss, security issue, or other consequence
arising from its use.

LULU is an autonomous agent that can edit files and execute shell commands.
Review its permission settings, understand what workspace it can access, and use
it entirely at your own risk.

## License

LULU is dual licensed under either the MIT license or the Apache License,
Version 2.0, at your option. See [LICENSE-MIT](LICENSE-MIT) and
[LICENSE-APACHE](LICENSE-APACHE).

Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion in the work by you, as defined in the Apache-2.0 license, shall be
dual licensed as above, without any additional terms or conditions.
