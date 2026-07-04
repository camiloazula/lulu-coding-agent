# Contributing to LULU - Local Coding Agent

Thanks for your interest in contributing.

## Building and testing

Requires Rust 1.95 or newer and [`just`](https://github.com/casey/just).

Run the full gate before pushing — it is exactly what CI runs:

```sh
just verify   # = cargo fmt --all --check + cargo lint + cargo test --workspace
```

CI additionally runs `cargo test --workspace --all-features`, a permissive-only
dependency-license gate (`cargo deny check licenses`, see `deny.toml`), and an
MSRV check build on Rust 1.95.

## Ground rules

- Architecture and repository conventions live in [GUIDELINES.md](GUIDELINES.md)
  (written for contributors and coding agents). The short version: add
  features as `capability-*` crates, not as agent edits.
- `unsafe` is forbidden workspace-wide.
- `cargo lint` (the clippy alias in `.cargo/config.toml`) must pass with zero
  warnings; don't re-enable the documented per-lint opt-outs.
- Keep the MSRV at 1.95 — don't use newer APIs without discussing a bump.

## Reporting issues

Use GitHub issues for bugs and feature requests. For security
vulnerabilities, follow [SECURITY.md](SECURITY.md) instead of opening a
public issue.

## License

By contributing, you agree that your contributions are dual licensed under
the MIT license and the Apache License, Version 2.0, as described in
[README.md](README.md), unless you explicitly state otherwise.
