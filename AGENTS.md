# AGENTS.md

This file is for coding agents working on this repository. The rules are in
`GUIDELINES.md`, and this file holds none of them.

## What lulu is

`lulu` is a local, offline-first coding agent, written in Rust. One agent runs a
tool-using model loop, and every feature is a capability plugged into it.

The Cargo workspace has three folders:

- `clients/` holds the frontends: `cli` (the `lulu` terminal UI), `acp` (the
  Agent Client Protocol server for editors) and `app` (the desktop window).
- `sdk/` holds what a client builds on: the model interface, the providers and
  the `agent` that drives turns.
- `capabilities/` holds the features, one `capability-*` crate each: sessions
  (`memory`), compaction, permission, the file system and shell (`io`), the
  workspace context and more.

[docs/design/architecture.md](docs/design/architecture.md) describes the layers
and what each crate owns.

## Before you change code

- Read [GUIDELINES.md](GUIDELINES.md). It holds every rule and the code
  standard, and links each rule to its detail.
- Read [docs/glossary.md](docs/glossary.md). It gives each word one meaning.

## Build and check

Plain `just` lists the recipes. These are the ones you use:

- `just verify` is the gate. It runs the format check, clippy, every test with
  coverage, the sandbox-less build, the dependency checks and the notices
  check. It passes before a pull request opens.
- `just test` runs every test without coverage, which is quicker while you work.
- `just lint` runs clippy on the whole workspace, and `just format` applies
  rustfmt.
- `cargo run -p lulu` starts the terminal UI, and `just run-app` opens the
  desktop app.
- `just notices` rewrites the third-party notices after a dependency change.

[CONTRIBUTING.md](CONTRIBUTING.md) has the rest: the tools `just verify` needs,
what is built on each platform, the app bundle and how to submit a change.

## Where things live

- [README.md](README.md): what lulu is, how to install and use it.
- [docs/configuration.md](docs/configuration.md): settings, config files,
  providers, permission modes, profiles and environment variables.
- [SECURITY.md](SECURITY.md): how to report a vulnerability and what lulu
  guarantees.
- [CONTRIBUTING.md](CONTRIBUTING.md): building, the gates, the app bundle,
  submitting.
- [GUIDELINES.md](GUIDELINES.md): the rules the code follows.
- [docs/glossary.md](docs/glossary.md): what each word means in the docs and the
  code.
- [docs/design/](docs/design/): the specs, one page per area, from
  architecture to the terminal UI, the app and ACP.
- [docs/plugins.md](docs/plugins.md): writing and installing plugins.
