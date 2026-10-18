# Run `just <target>`. Install just with `brew install just`.
#
# Recipes name their packages with `-p`, never `--workspace`: the desktop app
# (`lulu-app`) is built on GPUI, which takes minutes and a Mac to compile, so
# only the app's own recipes (`clippy-app`, `test-app`, `run-app`) build it.
# `clients/cli/tests/architecture.rs` keeps `core` naming every other package.

core := "-p lulu -p acp -p agent -p model -p providers -p capabilities-core -p config -p secure-storage -p credential-store -p keyed-http -p telemetry -p tool-macro -p redaction -p lulu-sdk -p capability-io -p capability-permission -p capability-memory -p sessions -p capability-redaction -p capability-sanitizer -p capability-grounding -p capability-compaction -p capability-workspace-context -p capability-skills -p capability-code -p capability-browser -p capability-mcp -p capability-tool-search -p capability-vision -p capability-web-fetch -p web-search-core -p capability-web-search-ddg -p capability-web-search-exa -p capability-web-search-langsearch -p capability-web-search-tavily -p http-host -p sdk-agent"
app := "-p lulu-app"

# Plain `just` lists the available recipes.
_default:
    @just --list --unsorted

# Full local gate: format, lint, test. Never builds the app.
verify: format-check lint test

# The clippy gate (the `cargo lint` alias in .cargo/config.toml runs the same).
lint:
    cargo clippy {{core}} --all-targets --all-features -- -D warnings

# Fail if anything isn't rustfmt-clean (the app included: rustfmt compiles nothing).
format-check:
    cargo fmt --all --check

# Apply rustfmt in place.
format:
    cargo fmt --all

# Tests. `--locked`: fail if Cargo.lock would need updating.
test:
    cargo test {{core}} --all-features --locked

# `cargo check` on the minimum supported Rust version.
msrv:
    rustup run 1.95 cargo check {{core}} --all-targets --all-features --locked

# Dependency gates: licences, bans, sources and RustSec advisories (deny.toml),
# over the whole graph, the app's included (metadata only, no build).
deny:
    cargo deny check

# Line coverage, with the floor main must keep. The app is not counted: its
# views are checked by its own screenshot test.
# Needs `cargo install cargo-llvm-cov` and `rustup component add llvm-tools-preview`.
coverage:
    cargo llvm-cov {{core}} --all-features --locked --fail-under-lines 70

# See the ratcheted unwrap()/expect() debt that the gate currently defers.
debt:
    cargo clippy {{core}} --all-targets --all-features 2>&1 | grep -c '^warning:' || true

# Clippy for the desktop app, warnings denied. Slow (GPUI); run on its own.
clippy-app:
    cargo clippy {{app}} --all-targets -- -D warnings

# The desktop app's tests: its unit tests, and the headless screenshot test
# (macOS), which renders each board of docs/design/app.md §11, dark and light,
# into target/screenshots/ and compares it with docs/design/app-screens/ (a
# change to what the app draws is `cargo test -p lulu-app --test screenshots --
# bless`, and the diff read in review). Slow (GPUI); run on its own.
test-app:
    cargo test {{app}} --locked

# Open the desktop app on the configured model.
run-app:
    cargo run {{app}}

# cargo-about writes each binary's notices: the crates it ships with (normal
# dependencies, the union of the platforms deny.toml audits) and each licence
# text once (about.toml, about.hbs). It reads Cargo.lock and builds nothing;
# `--frozen` keeps it offline, so every machine writes the same file. Needs
# `cargo install cargo-about --locked --version 0.9.2`, the version the files
# are written with.
about := "cargo about generate --frozen --fail -c about.toml about.hbs"

# Write THIRD-PARTY-NOTICES-lulu.md and THIRD-PARTY-NOTICES-lulu-app.md, the
# third-party licences of each binary a release ships.
notices:
    just _notice lulu clients/cli THIRD-PARTY-NOTICES-lulu.md
    just _notice lulu-app clients/app THIRD-PARTY-NOTICES-lulu-app.md

# Fail when either notices file is not what `just notices` writes for Cargo.lock.
notices-check:
    mkdir -p target/notices
    just _notice lulu clients/cli target/notices/THIRD-PARTY-NOTICES-lulu.md
    just _notice lulu-app clients/app target/notices/THIRD-PARTY-NOTICES-lulu-app.md
    diff -u THIRD-PARTY-NOTICES-lulu.md target/notices/THIRD-PARTY-NOTICES-lulu.md
    diff -u THIRD-PARTY-NOTICES-lulu-app.md target/notices/THIRD-PARTY-NOTICES-lulu-app.md

# One binary's notices: a title, then cargo-about's list for its package.
_notice bin dir out:
    (printf '# Third-party notices: {{bin}}\n'; {{about}} -m {{dir}}/Cargo.toml) > {{out}}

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
