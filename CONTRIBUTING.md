# Contributing to LULU - Local Coding Agent

Thanks for your interest in contributing. This page is how to build, test and
submit a change. How the code is organised, and the rules it follows, are in
[GUIDELINES.md](GUIDELINES.md).

## Building

Requires Rust 1.95 or newer and [`just`](https://github.com/casey/just). Plain
`just` lists the recipes.

`rust-toolchain.toml` pins the toolchain the lints run with, so every
contributor gets the same clippy verdicts. Bump it together with
`RUSTUP_TOOLCHAIN` in `.github/workflows/{ci,coverage}.yml`. The MSRV is 1.95
(`rust-version` in `Cargo.toml`, mirrored in `clippy.toml` and the `justfile`;
edition 2021): do not use newer APIs without discussing a bump.

Run commands with the pinned toolchain: `cargo --version` in the repo should
print the version in `rust-toolchain.toml`. A Homebrew-installed Rust earlier on
`PATH` ignores that pin, uses its own clippy, and has no `llvm-tools-preview`.
Put `~/.cargo/bin` before Homebrew on `PATH`, or remove the Homebrew Rust.

## The gates

These are the only checks that decide whether a change can merge. Run them
locally, and paste the results in the pull request. Never push while a step
fails.

| Recipe | What it checks |
|---|---|
| `just verify` | `cargo fmt --all --check`, `cargo lint` (the clippy alias in `.cargo/config.toml`, zero warnings), and `cargo test --workspace --all-features --locked` |
| `just msrv` | a `cargo check` on Rust 1.95 |
| `just deny` | the dependency gates in `deny.toml`: permissive licences only, crates.io only, no RustSec advisories |
| `just coverage` | line coverage against the floor in the `justfile` (`--fail-under-lines`, mirrored in `.github/workflows/coverage.yml`); raise both as coverage lands, never lower them to pass |

Run `cargo lint` on its own first: a lint error is cheaper to find before the
long test build than after it.

`just deny` and `just coverage` need tools `just verify` does not. Install them
once:

```sh
cargo install cargo-deny                    # for just deny
cargo install cargo-llvm-cov                # for just coverage
rustup component add llvm-tools-preview     # for just coverage
```

Other recipes:

- `just screenshots` regenerates the README's tour and stills from the headless
  UI tests.
- `just dogfood` and `just promptbench` check a real model, so they are not part
  of the gates; see [weak-model guards](docs/design/weak-model-guards.md).
- A change to what the terminal UI draws updates its golden screens: run
  `cargo test -p lulu --all-features -- --ignored bless_the_golden_screens` and
  read the diff before committing it.

## Submitting a change

- `main` takes pull requests only.
- Commit messages describe the change and why. No tool trailers (no
  `Co-Authored-By` or "Generated with" lines) on commits or pull request
  descriptions.
- Nothing is released yet. When there is a release, it is a version bump pull
  request, a tag that is never moved, release notes on GitHub, and a Homebrew
  formula bump.

## Reporting issues

Use GitHub issues for bugs and feature requests. For security vulnerabilities,
follow [SECURITY.md](SECURITY.md) instead of opening a public issue.

## License

By contributing, you agree that your contributions are dual licensed under the
MIT license and the Apache License, Version 2.0, as described in
[README.md](README.md), unless you explicitly state otherwise.
