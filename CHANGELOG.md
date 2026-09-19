# Changelog

## 0.1.0 — 2026-09-18

First public release.

- One flat tool-using agent loop with a terminal UI, and every feature a
  pluggable capability: permission gating, workspace IO and shell, code
  maps and AST search, web search (DuckDuckGo, Exa, Tavily) and fetch
  behind an SSRF gate, browser control, thinking effort, context
  compaction, secret redaction, vision, session context, grounding, Agent
  Skills, MCP servers and deferred tool loading.
- Anthropic and OpenAI providers, each with a `base_url` override for
  compatible endpoints, so local servers such as Ollama, llama.cpp and vLLM
  run through the OpenAI protocol.
- Three modes of one binary: the TUI, `--one-shot`, and `acp` for editors
  that speak the Agent Client Protocol, with saved sessions reopened from
  the editor.
- Telemetry is inert by default: nothing leaves the machine until an OTLP
  endpoint is configured, and payloads are exported only when
  `capture_payloads` is on.
- Everything the agent writes under the home directory and the workspace
  is owner-only.
