# Run `just <target>`. Install just with `brew install just`.
#
# Every recipe that builds builds the whole workspace, the desktop app
# included, with the one Rust in rust-toolchain.toml.
#
# `test`, `coverage` and `no-sandbox` set the soft limit on open files to 4096:
# macOS's default of 256 is too few for the `lulu` tests. It is on cargo's own
# line because each line is its own shell, and `;` still runs cargo where the
# hard limit is lower.

# Plain `just` lists the available recipes.
_default:
    @just --list --unsorted

# The gate, and the only one (CONTRIBUTING.md). It compiles twice: clippy's
# check pass, and one instrumented build of every test, which runs them and
# measures coverage.
# Every check: format, clippy, tests with coverage, dependencies, notices.
verify: format-check lint coverage no-sandbox deny notices-check

# The `cargo lint` alias in .cargo/config.toml runs the same.
# Clippy on the whole workspace, warnings denied.
lint:
    cargo clippy --workspace --all-targets --all-features --locked -- -D warnings

# The platform without an OS sandbox (Windows), its code compiled and its
# tests run on this machine: `--cfg lulu_no_sandbox` builds that path, in a
# target folder of its own so the main build's cache stays. A Windows target
# itself is not built here: the C code in tree-sitter needs Windows' headers
# (CONTRIBUTING.md, "What is built and tested where").
no-sandbox:
    ulimit -Sn 4096; RUSTFLAGS="--cfg lulu_no_sandbox -D warnings" cargo test --locked --target-dir target/no-sandbox -p capabilities-core -p capability-io -p capability-plugins -p agent --lib

# Fail if anything isn't rustfmt-clean.
format-check:
    cargo fmt --all --check

# Apply rustfmt in place.
format:
    cargo fmt --all

# `just verify` runs them again in its one instrumented build. `--locked`:
# fail if Cargo.lock would need updating. The app's screenshot test writes its
# boards to target/screenshots/ and compares them with clients/app/tests/screens/;
# a change to what the app draws is `cargo test -p lulu-app --test screenshots
# -- bless`, and the diff read in review.
# Every test, without coverage: quicker while working.
test:
    ulimit -Sn 4096; cargo test --workspace --all-features --locked

# Raise the floor as coverage lands, never lower it to pass. A failing test
# fails it too. The app's files are not counted: its views are checked by its
# screenshot test, not by lines. Only the last run's coverage data is removed,
# not the build (`--no-clean`): cargo rebuilds what changed, so a run after a
# small change does not compile the whole workspace again.
# Every test, run once in an instrumented build, with the line-coverage floor.
coverage:
    cargo llvm-cov clean --profraw-only
    ulimit -Sn 4096; cargo llvm-cov --no-clean --workspace --all-features --locked --ignore-filename-regex 'clients/app/|_tests/' --fail-under-lines 70

# The references are CI's renders (its macOS runner), so a change to what the
# app draws is blessed from the boards a failed `verify` run keeps: `run` is
# the run's id (`gh run list`). Needs `gh`. Read the PNG diff before committing.
# Bless the app's screenshot boards from a CI run's artifact.
bless-from-ci run:
    rm -rf target/ci-screenshots
    gh run download {{run}} -n screenshots -D target/ci-screenshots
    for board in clients/app/tests/screens/*.png; do cp "target/ci-screenshots/$(basename "$board")" "$board"; done
    git status --short clients/app/tests/screens

# Metadata only, no build.
# Dependency gates (deny.toml): licences, bans, sources, RustSec advisories.
deny:
    cargo deny check

# See the ratcheted unwrap()/expect() debt that the gate currently defers.
debt:
    cargo clippy --workspace --all-targets --all-features 2>&1 | grep -c '^warning:' || true

# Open the desktop app on the configured model.
run-app:
    cargo run -p lulu-app

# The bundle is also what lets the system deliver notifications (CONTRIBUTING.md,
# "The app bundle"). macOS only; needs Xcode's command line tools (`sips`,
# `iconutil`, `plutil`, `vtool`, `codesign`). The binary is built with
# `[profile.dist]` (Cargo.toml), which `lulu`'s own installs do not use.
# It reads the binary from cargo's own target directory (`target` here is
# `cargo metadata`'s `target_directory`: CARGO_TARGET_DIR or `build.target-dir`
# count), never from a path it assumes.
# Build the desktop app as <target>/bundle/Lulu.app, with an ad hoc seal and no developer.
bundle target=`cargo metadata --format-version 1 --no-deps | sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p'`:
    cargo build -p lulu-app --profile dist --locked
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

# Count the static floor of a request (system prompt, workspace block,
# tool-search note, tool schemas) on a live engine's count_tokens endpoint and
# print each part's bytes and tokens. Manual: it needs an engine. MODEL=openai:id,
# PROMPTBENCH_BASE_URL (clients/cli/tests/request_size.rs; the byte sizes it
# pins run in every `just verify`).
request-size:
    cargo test -p lulu --locked --test request_size -- --ignored --nocapture request_size_on_a_live_engine

# Run the thought watch over the whole thoughts of a saved trace record, the
# thinking policy (which cuts a thought) and the reply policy (which only
# records), and print for each where it would cut and what each bar of the
# stale meter counted (streak, tally, chorus and template): for tuning the
# thresholds on real data. Manual: set THOUGHT_WATCH_RECORD to a session's
# `.trace` file. It also runs the repository's own markdown and Rust through the
# watch and prints the files it cuts (sdk/agent/src/run/stream/thought_watch/tests/replay.rs).
thought-watch:
    cargo test -p agent --locked --lib -- --ignored --nocapture thought_watch::tests::replay

# Regenerate the terminal pictures (docs/tour.gif and the stills) from a
# scripted headless session — see clients/cli/src/tui/screenshots/mod.rs.
# The tests are `#[ignore]`d, so a plain `just test` never writes to docs/.
# The README's app pictures, docs/screenshots/app-{dark,light}.png, are copies
# of what `cargo test -p lulu-app --test screenshots -- readme` writes on macOS.
screenshots:
    cargo test -p lulu --all-features --locked -- --ignored screenshots --nocapture
