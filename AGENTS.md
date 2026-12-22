# AGENTS.md

This file orients a coding agent in this repository. It states no rule: the
rules are all in [GUIDELINES.md](GUIDELINES.md).

## The workspace

`lulu` is a local, offline-first coding agent. Its Cargo workspace has three
folders:

- `clients/`: the frontends. `cli` is the `lulu` terminal UI, `acp` serves
  editors over the Agent Client Protocol, and `app` is the desktop window.
- `sdk/`: what a client builds on. `model` is the model interface,
  `providers` the HTTP backends, and `agent` drives turns: its `op_loop/`
  serves a frontend's ops one at a time, `run/` drives one run of the model
  through tools, and the rest of its root groups what every frontend shares
  (`turn/`, `input/`, `commands/`, `settings/`, `present/`).
  `capabilities-core` is the contract every capability implements. It is built on seven crates it
  re-exports (`shell-syntax`, `tool-types`, `session-state`,
  `workspace-files`, `shell-jobs`, `context-store`, `integrations`); `sessions`
  is memory's file store, and `lulu-sdk` the umbrella a client builds on.
- `capabilities/`: the features (`io`, `memory`, `permission`,
  `compaction` and more), each a `capability-*` crate in a folder named
  without the prefix.

[docs/architecture.md](docs/architecture.md) says what each crate owns.

## Before you change code

- Read [GUIDELINES.md](GUIDELINES.md): every rule, with a link to its detail
  where it has more.
- Read [docs/glossary.md](docs/glossary.md): what each word means.

## Commands

Plain `just` lists every recipe.

- `just verify` is the gate: the format check, clippy, every test with
  coverage, the no-sandbox build and its tests, the dependency checks and the
  notices check. [CONTRIBUTING.md](CONTRIBUTING.md#the-gates) says what each
  checks and when it must pass.
- `just test` runs every test without coverage, quicker while you work.
- `just lint` runs clippy, and `just format` applies rustfmt.
- `cargo run -p lulu` starts the terminal UI; `just run-app` opens the app.
- `just notices` rewrites the third-party notices after a dependency change.

## Where things live

- [README.md](README.md): what lulu is, and how to install and use it.
- [CONTRIBUTING.md](CONTRIBUTING.md): the tools to install, building, the
  gates, what is built on each platform, the app bundle, submitting a change.
- [docs/configuration.md](docs/configuration.md): settings, config files,
  providers, permission modes, profiles and environment variables.
- [docs/architecture.md](docs/architecture.md): how the code is laid out and
  why, and what to know before changing each area.
- [docs/glossary.md](docs/glossary.md): what each word means.
- [docs/plugins.md](docs/plugins.md): writing and installing plugins.
- [SECURITY.md](SECURITY.md): what lulu guarantees, and how to report a
  vulnerability.
