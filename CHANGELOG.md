# Changelog

## 0.1.0 — 2026-07-04

Initial public release.

- One flat tool-using agent loop (ratatui TUI) with pluggable capabilities:
  permission gating, workspace IO and shell, web search (DuckDuckGo, Exa,
  Tavily) and fetch, browser control, thinking configuration, context
  compaction, redaction, vision, session context, Agent Skills, and MCP
  servers.
- Anthropic and OpenAI providers, each with a `base_url` override for
  compatible endpoints.
- Telemetry is inert by default: nothing is exported until an OTLP endpoint
  is explicitly configured.
