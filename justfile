# Run `just <target>`. Install just with `brew install just`.
#
# Recipes name their packages with `-p`, never `--workspace`: the desktop app
# (`lulu-app`) is built on GPUI, which takes minutes and a Mac to compile, so
# only the app's own recipes (`clippy-app`, `test-app`, `run-app`, `bundle`) build it.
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

# The bundle is also what lets the system deliver notifications (CONTRIBUTING.md,
# "The app bundle"). macOS only; needs Xcode's command line tools (`sips`,
# `iconutil`, `plutil`, `vtool`, `codesign`). The binary is built with
# `[profile.dist]` (Cargo.toml), which `lulu`'s own installs do not use.
# It reads the binary from cargo's own target directory (`target` here is
# `cargo metadata`'s `target_directory`: CARGO_TARGET_DIR or `build.target-dir`
# count), never from a path it assumes.
# Build the desktop app as <target>/bundle/Lulu.app, with an ad hoc seal and no developer.
bundle target=`cargo metadata --format-version 1 --no-deps | sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p'`:
    cargo build {{app}} --profile dist --locked
    just _assemble {{target}}/dist/lulu-app {{ `cargo pkgid -p lulu-app | sed 's/.*@//'` }} {{target}}/bundle

# Assemble `out`/Lulu.app around the binary `bin`: the Info.plist of
# clients/app/bundle with the version in it, the icon (clients/app/assets/icon.png
# as an .icns), and the licences and the notices in its Resources. Then an ad hoc
# seal over all of it: without one the Info.plist is not bound to the binary and
# the system treats the bundle as broken. The bundle test (clients/app/tests/bundle.rs)
# runs this with a throwaway `out`.
_assemble bin version out:
    rm -rf {{out}}/Lulu.app {{out}}/Lulu.iconset
    mkdir -p {{out}}/Lulu.app/Contents/MacOS {{out}}/Lulu.app/Contents/Resources {{out}}/Lulu.iconset
    cp {{bin}} {{out}}/Lulu.app/Contents/MacOS/lulu-app
    sed -e 's/@VERSION@/{{version}}/g' -e "s/@MINOS@/$(xcrun vtool -show-build {{bin}} | awk '$1 == "minos" { print $2 }')/g" clients/app/bundle/Info.plist > {{out}}/Lulu.app/Contents/Info.plist
    plutil -lint {{out}}/Lulu.app/Contents/Info.plist
    for size in 16 32 128 256 512; do sips -z $size $size clients/app/assets/icon.png --out {{out}}/Lulu.iconset/icon_${size}x${size}.png > /dev/null; sips -z $((size * 2)) $((size * 2)) clients/app/assets/icon.png --out {{out}}/Lulu.iconset/icon_${size}x${size}@2x.png > /dev/null; done
    iconutil -c icns {{out}}/Lulu.iconset -o {{out}}/Lulu.app/Contents/Resources/Lulu.icns
    cp LICENSE-MIT LICENSE-APACHE NOTICE THIRD-PARTY-NOTICES-lulu-app.md {{out}}/Lulu.app/Contents/Resources/
    rm -r {{out}}/Lulu.iconset
    codesign --force --sign - {{out}}/Lulu.app
    codesign --verify --strict {{out}}/Lulu.app
    du -sh {{out}}/Lulu.app

# `identity` is a "Developer ID Application: ..." name or hash from `security
# find-identity -v -p codesigning`; `-` signs ad hoc: a seal, but no developer.
# Sign the bundle with the hardened runtime and a secure timestamp, then verify it.
bundle-sign identity target=`cargo metadata --format-version 1 --no-deps | sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p'`:
    codesign --force --options runtime --timestamp --sign "{{identity}}" {{target}}/bundle/Lulu.app
    codesign --verify --strict --verbose=2 {{target}}/bundle/Lulu.app

# `profile` is a keychain profile made once with `xcrun notarytool store-credentials`.
# Notarize the signed bundle with Apple and staple the ticket to it.
bundle-notarize profile target=`cargo metadata --format-version 1 --no-deps | sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p'`:
    ditto -c -k --keepParent {{target}}/bundle/Lulu.app {{target}}/bundle/Lulu-notarize.zip
    xcrun notarytool submit {{target}}/bundle/Lulu-notarize.zip --keychain-profile "{{profile}}" --wait
    xcrun stapler staple {{target}}/bundle/Lulu.app
    xcrun stapler validate {{target}}/bundle/Lulu.app
    rm {{target}}/bundle/Lulu-notarize.zip

# Holds Lulu.app with LICENSE-MIT, LICENSE-APACHE, NOTICE and
# THIRD-PARTY-NOTICES-lulu-app.md beside it; refused when the notices are behind
# Cargo.lock. Run `just bundle` (then `bundle-sign`, `bundle-notarize`) first.
# Zip the bundle as the release archive, <target>/bundle/lulu-app-v<version>-<triple>.zip.
bundle-archive target=`cargo metadata --format-version 1 --no-deps | sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p'`: notices-check
    just _archive {{ `cargo pkgid -p lulu-app | sed 's/.*@//'` }} {{ `rustc -vV | sed -n 's/^host: //p'` }} {{target}}/bundle

_archive version triple out:
    rm -rf {{out}}/lulu-app-v{{version}}-{{triple}} {{out}}/lulu-app-v{{version}}-{{triple}}.zip
    mkdir -p {{out}}/lulu-app-v{{version}}-{{triple}}
    ditto {{out}}/Lulu.app {{out}}/lulu-app-v{{version}}-{{triple}}/Lulu.app
    cp LICENSE-MIT LICENSE-APACHE NOTICE THIRD-PARTY-NOTICES-lulu-app.md {{out}}/lulu-app-v{{version}}-{{triple}}/
    ditto -c -k --keepParent {{out}}/lulu-app-v{{version}}-{{triple}} {{out}}/lulu-app-v{{version}}-{{triple}}.zip
    rm -r {{out}}/lulu-app-v{{version}}-{{triple}}
    ls -l {{out}}/lulu-app-v{{version}}-{{triple}}.zip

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
