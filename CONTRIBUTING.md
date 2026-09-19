# Contributing to LULU - Local Coding Agent

Thanks for your interest in contributing.

## Building and testing

Requires Rust 1.95 or newer and [`just`](https://github.com/casey/just).
`rust-toolchain.toml` pins the toolchain CI lints with, so clippy verdicts
match; `just` with no arguments lists the recipes.

Run the full gate before opening a pull request. It is what the CI job
runs:

```sh
just verify   # cargo fmt --all --check, cargo lint, cargo test --workspace --all-features --locked
```

CI also runs `just msrv` (a `cargo check` on Rust 1.95) and the dependency
gates in `deny.toml` (`just deny`: permissive licences only, crates.io
only, no RustSec advisories). `just coverage` measures line coverage with
the floor `.github/workflows/coverage.yml` enforces on `main`; raise the
floor as coverage lands, never lower it to pass. `just screenshots`
regenerates the README's tour and stills from the headless UI tests.

## Ground rules

- Architecture and repository conventions live in [GUIDELINES.md](GUIDELINES.md)
  (written for contributors and coding agents). The short version: add
  features as `capability-*` crates, not as agent edits.
- `unsafe` is forbidden workspace-wide.
- `cargo lint` (the clippy alias in `.cargo/config.toml`) must pass with
  zero warnings; don't re-enable the documented per-lint opt-outs.
- Keep the MSRV at 1.95: don't use newer APIs without discussing a bump.
- `main` takes pull requests only. A release is a version bump pull
  request, a tag that is never moved, release notes on GitHub, and a
  Homebrew formula bump.
- Commit messages describe the change and why; no tool trailers.

## Reporting issues

Use GitHub issues for bugs and feature requests. For security
vulnerabilities, follow [SECURITY.md](SECURITY.md) instead of opening a
public issue.

## License

By contributing, you agree that your contributions are dual licensed under
the MIT license and the Apache License, Version 2.0, as described in
[README.md](README.md), unless you explicitly state otherwise.
