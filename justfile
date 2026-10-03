# Run `just <target>`. Install just with `brew install just`.

# Plain `just` lists the available recipes.
_default:
    @just --list --unsorted

# Full local gate — mirrors CI: format, lint, test.
verify: format-check lint test

# The clippy gate (delegates to the `cargo lint` alias in .cargo/config.toml).
lint:
    cargo lint

# Fail if anything isn't rustfmt-clean.
format-check:
    cargo fmt --all --check

# Apply rustfmt in place.
format:
    cargo fmt --all

# Tests. `--locked` matches CI: fail if Cargo.lock would need updating.
test:
    cargo test --workspace --all-features --locked

# `cargo check` on the minimum supported Rust version; CI runs this too.
msrv:
    rustup run 1.95 cargo check --workspace --all-targets --all-features --locked

# Dependency gates: licences, bans, sources and RustSec advisories (deny.toml).
deny:
    cargo deny check

# Line coverage for the workspace, with the floor CI enforces on main.
# Needs `cargo install cargo-llvm-cov` and `rustup component add llvm-tools-preview`.
coverage:
    cargo llvm-cov --workspace --all-features --locked --fail-under-lines 70

# See the ratcheted unwrap()/expect() debt that the gate currently defers.
debt:
    cargo clippy --workspace --all-targets --all-features 2>&1 | grep -c '^warning:' || true

# Ask the configured model the context-window question on this repository
# and check the answer (the dogfood gate; clients/cli/tests/dogfood.rs). Manual:
# it needs a model. MODEL=provider:id picks another model.
dogfood runs="1":
    DOGFOOD_RUNS={{runs}} cargo test -p lulu --locked --test dogfood -- --ignored --nocapture

# Run four small coding tasks one-shot on the configured local model, in a
# throwaway fixture workspace and home, and print one table: passes, requests,
# prompt tokens and how many the server reused, first-token time. Manual: it
# needs a model. PROMPTBENCH_RUNS, PROMPTBENCH_TASKS, MODEL=openai:id,
# PROMPTBENCH_BASE_URL, PROMPTBENCH_INSTRUCTIONS=path (clients/cli/tests/promptbench).
promptbench:
    cargo test -p lulu --locked --test promptbench -- --ignored --nocapture

# Regenerate the README visuals (docs/tour.gif, docs/screenshots/*.png) from a
# scripted headless session — see clients/cli/src/tui/screenshots/mod.rs.
# The tests are `#[ignore]`d, so a plain `just test` never writes to docs/.
screenshots:
    cargo test -p lulu --all-features --locked -- --ignored screenshots --nocapture
