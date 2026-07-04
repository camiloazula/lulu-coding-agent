# lulu

lulu is a local coding agent TUI written in Rust. It runs one flat tool-using
agent loop and adds functionality through pluggable capabilities: permission
gating, workspace IO and shell, web search and fetch, browser control, thinking
configuration, context compaction, redaction, vision, session context, Agent
Skills, and Model Context Protocol (MCP) servers.

The binary is `lulu`, built from the Cargo workspace under `crates/`.

## Providers

lulu supports Anthropic and OpenAI providers only. Each provider supports a
`base_url` override, so compatible local or proxied endpoints can be used
without adding new provider names.

## Privacy And Telemetry

By default, no telemetry leaves your machine. lulu writes local logs under
`~/.lulu/logs/`.

Data leaves the machine only when you configure an OTLP telemetry endpoint or
when you choose a model provider endpoint that sends prompts to an external
service. The redaction capability scrubs common secret patterns before model
requests are serialized, but it is not a substitute for reviewing what you ask
an autonomous agent to read, edit, or execute.

## Install

Requires Rust 1.95 or newer.

```sh
cargo install --locked --git https://github.com/nakedcity/lulu-coding-agent lulu
```

## Quickstart

Set an API key for one supported provider, then run the TUI.

```sh
export ANTHROPIC_API_KEY=...
# or
export OPENAI_API_KEY=...

lulu
```

## Documentation

Architecture and repository conventions live in [CLAUDE.md](CLAUDE.md) — it is
written for contributors and coding agents, not as end-user documentation.
Contribution and build/test instructions are in
[CONTRIBUTING.md](CONTRIBUTING.md). Security reporting instructions are in
[SECURITY.md](SECURITY.md).

## Disclaimer

This software is provided "AS IS", without warranty of any kind. The author is
not responsible for any damage, data loss, security issue, or other consequence
arising from its use.

lulu is an autonomous agent that can edit files and execute shell commands.
Review its permission settings, understand what workspace it can access, and use
it entirely at your own risk.

## License

lulu is dual licensed under either the MIT license or the Apache License,
Version 2.0, at your option. See [LICENSE-MIT](LICENSE-MIT) and
[LICENSE-APACHE](LICENSE-APACHE).

Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion in the work by you, as defined in the Apache-2.0 license, shall be
dual licensed as above, without any additional terms or conditions.
