# Run `just <target>`. Install just with `brew install just`.

# Full local gate — mirrors CI: format, lint, test.
verify: fmt-check lint test

# The clippy gate (delegates to the `cargo lint` alias in .cargo/config.toml).
lint:
    cargo lint

# Fail if anything isn't rustfmt-clean.
fmt-check:
    cargo fmt --all --check

# Apply rustfmt in place.
fmt:
    cargo fmt --all

# Tests.
test:
    cargo test --workspace

# See the ratcheted unwrap()/expect() debt that the gate currently defers.
debt:
    cargo clippy --workspace --all-targets --all-features 2>&1 | grep -c '^warning:' || true
