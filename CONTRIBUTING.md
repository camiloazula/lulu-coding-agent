# Contributing to LULU - Local Coding Agent

Thanks for your interest in contributing. This page is how to build, test and
submit a change. The rules the code follows are in
[GUIDELINES.md](GUIDELINES.md), and how it is organised in
[docs/architecture.md](docs/architecture.md).

## Building

Requires [`just`](https://github.com/casey/just) and rustup; plain `just`
lists the recipes. The guards,
[milo-guards](https://github.com/camiloazula/milo-guards), come from
crates.io like every other dependency; a bump is one line in `Cargo.toml`
and `cargo update -p milo-guards`. To try a guard checkout before its release,
point cargo at it for one command, with the path to your checkout (absolute,
or relative to the directory you run in):
`cargo test --config 'patch.crates-io.milo-guards.path="/path/to/milo-guards/crates/guards"'`.
It rewrites `Cargo.lock` (the guards lose their registry source), so run
`git checkout Cargo.lock` before the gates, which are `--locked`.

One Rust builds everything: `rust-toolchain.toml` pins it (rustup installs it,
with clippy, rustfmt and `llvm-tools-preview`, the first time `cargo` runs
here), so every contributor gets the same clippy verdicts. It is also the
minimum supported version (`rust-version` in `Cargo.toml`) and the version CI
runs (`RUSTUP_TOOLCHAIN` in `.github/workflows/ci.yml`);
`clients/cli/tests/architecture.rs` fails when they differ. Bump them together,
to the newest stable. Edition 2021.

Run commands with the pinned toolchain: `cargo --version` in the repo should
print the version in `rust-toolchain.toml`. A Homebrew-installed Rust earlier on
`PATH` ignores that pin, uses its own clippy, and has no `llvm-tools-preview`.
Put `~/.cargo/bin` before Homebrew on `PATH`, or remove the Homebrew Rust.

## The gates

`just verify` is the gate: CI runs it on every pull request (with Linux and
Windows beside it, "What is built and tested where" below), and a change
merges only when CI is green. Run it locally while working when you have a
Mac. It runs, in order, over the whole workspace, the desktop app
included:

| Recipe | What it checks |
|---|---|
| `just format-check` | `cargo fmt --all --check` |
| `just lint` | clippy, `--all-targets --all-features`, zero warnings (`cargo lint` runs the same) |
| `just coverage` | every test, `--all-features --locked`, run once in an instrumented build, and line coverage against the floor in the `justfile` (`--fail-under-lines`; the app's files are not counted) |
| `just no-sandbox` | the platform-without-an-OS-sandbox path (Windows'), built on this machine with `--cfg lulu_no_sandbox` in `target/no-sandbox` and the lib tests of `capabilities-core`, `capability-io`, `capability-plugins` and `agent` run on it, warnings denied |
| `just deny` | `cargo deny check`: the dependency gates in `deny.toml` (licences, bans, sources, RustSec advisories) |
| `just notices-check` | both notices files match `Cargo.lock`: fails when a dependency was added, removed or bumped without `just notices` |

It compiles twice: clippy's check pass, and the one instrumented build every
test runs from. The tests include the desktop app's: its unit tests and the
headless screenshot test (macOS, [below](#golden-files-and-screenshots)), which
also runs a live turn against a loopback fake model and scrolls a 2,000-step
session. `just test` runs every test without coverage, quicker while working.

`just test`, `just coverage` and `just no-sandbox` set the soft limit on open
files to 4096, because macOS's default of 256 is too few for the `lulu` tests.
For a plain `cargo test` on macOS, run `ulimit -n 4096` first.

Clippy reads `rust-version` and its `incompatible_msrv` lint fails on an API
newer than it, so no gate needs a second compiler.
`clients/cli/tests/architecture.rs` also fails when `verify` skips a gate, when
clippy or coverage leaves a package out, when a recipe picks another
compiler, or when a library (a package outside `clients/` and `examples/`)
depends on `anyhow` (`architecture/program_edge.rs`): a library returns a
typed error ([Architecture](docs/architecture.md#errors)).
The `code_standard` test (`clients/cli/tests/code_standard/`) holds the code
standard (GUIDELINES.md, "Code standard"). Every rule it counts but
`word-collision` is a limit (`ratchet::LIMITS`): any count of it fails, and
`UPDATE_CODE_STANDARD=1` refuses to write it to `baseline.tsv`, but for a row
kept on purpose (`ratchet::KEPT`, added or raised by review only, with the
decision beside it), which is in the baseline at exactly its count and cannot
grow past it. `word-collision`, the glossary's record, is the one ratchet: the
test fails when its count differs from the baseline, so when you remove a
collision, lower or remove its row. It counts
the naming rules too (GUIDELINES.md, "Names"): short forms, a parameter not
named its type's word, two bare `bool`s in a call, vague names, and ticket,
audit and rule numbers in comments; and it reads `docs/glossary.md`, failing
when an entry cites a path that is gone or an item its file does not
declare. Clippy's `disallowed-names` in `clippy.toml` is the list of short
forms, so an editor flags one as it is typed.
`clients/cli/tests/doc_links.rs` fails when a relative Markdown link or
`#anchor` lands nowhere, or when a page under `docs/` carries a status line.

`just verify` needs three tools beyond Rust. Install them once:

```sh
cargo install cargo-deny                            # for just deny
cargo install cargo-about --locked --version 0.9.2  # for just notices and notices-check
cargo install cargo-llvm-cov                        # for just coverage
```

## Where a test goes

A module's unit tests are a file beside it: `x.rs` declares
`#[cfg(test)] mod tests;` and the tests are `x/tests.rs`, which starts with a
`//!` line that says what it holds. Past 800 lines, `x/tests.rs` is the map:
it keeps the helpers its children share and declares them, one subject each
in `x/tests/<topic>.rs`; a helper one child uses lives in that child, private.
A test of several modules together is a file in the crate's `tests/` folder.
A file named `tests.rs` or `*_tests.rs`, or under a folder named `tests` or
`*_tests`, is test code to the scans of the source
(`clients/cli/src/source_scan.rs`, which the code standard's test and the
clients' own scans read).

A test waits for what it waits on by its own signal: a request seen, a file
written, a process gone. A limit a test must run past is followed only by what
is certain once it has passed, and a limit it must stay inside is 30 s or more,
so that a slow machine makes a test slow and never red.

A test that runs on Windows starts no `sh`, `true`, `sleep` or `kill` by name:
it runs a line through the shell lulu runs
(`capabilities_core::shell_program`), and learns that a command's processes are
gone from `shell-jobs`' `Witness` (its `test-support` feature).

## Golden files and screenshots

What a person or a model reads is pinned by files in the repository. A change to
it rewrites them in the same pull request, and the diff is read in review.

| What changed | Rewrite with |
|---|---|
| What the TUI draws (`clients/cli/src/panels/render_tests/screens/`) | `cargo test -p lulu --all-features -- --ignored bless_the_golden_screens` |
| A tool's model-facing schema | `UPDATE_GOLDEN=1 cargo test -p <crate> golden` |
| What the app draws (`clients/app/tests/screens/`) | `just bless-from-ci <run>` (below) |

A change to what ACP sends is pinned by the protocol tests
(`clients/acp/src/protocol_tests.rs`).

The Security screens without an OS sandbox are the `*-no-sandbox.txt` files;
`RUSTFLAGS="--cfg lulu_no_sandbox"` before the TUI's command rewrites them.

Each app board is a headless render, dark and light, of a scripted session on a
held clock, compared with its reference and written to `target/screenshots/`,
with a `-diff.png` beside a board that differs. The references are the renders
of CI's macOS runner (`macos-26`, pinned in `.github/workflows/ci.yml`), since
each macOS version smooths glyph edges its own way; off CI the comparison is
looser. `just bless-from-ci <run>` copies the boards CI rendered in a failed
`verify` run over the references (it needs `gh`; the run keeps them for a week).
While you work on a board, `bless` below writes this machine's renders, which CI
may find different.

The app's screenshot test lists what it runs in one table,
`clients/app/tests/screenshots/suites.rs`: each suite names its checks, each a
board (drawn dark and light and compared with its reference) or a flow (it
asserts and compares no picture). A board or flow no suite lists fails the
build, and one listed twice fails the run.

```sh
cargo test -p lulu-app --test screenshots -- list            # every suite, its checks, the groups
cargo test -p lulu-app --test screenshots -- sidebar         # one suite, or a group of them
cargo test -p lulu-app --test screenshots -- sidebar bless   # and write its references that changed
```

`-- bless` alone draws every board and writes the references, and runs no
flow. On every Unix the test checks its table and `-- list` prints it; its
boards and flows run on macOS only (below).

## The app bundle

`just bundle` builds the desktop app as `target/bundle/Lulu.app`, sealed ad
hoc; a release goes on with `just bundle-sign <identity>` (the hardened
runtime and a secure timestamp), `just bundle-notarize <profile>` (Apple's
notarization, its ticket stapled) and `just bundle-archive` (the zip, below).
macOS only: the recipes need Xcode's command line tools.

gpui delivers a system notification only to a process that has a bundle id, so
a build run with `cargo run` shows the in-window card and nothing else. From
the bundle, a question in a session while the window is **behind** (another
application in front) is posted with **Allow once**, **Deny** and the body,
which opens the session; the dock icon carries the count of sessions waiting.
With the window in front a question is a card in the window and never reaches
the system, whichever session is in front. A notification carries a mark of
the launch that posted it, and the app takes back what it posted when it quits,
so a banner an earlier launch left behind answers nothing now.

What is checked without a person is in the app's tests (`just verify` runs them):

- `clients/app/tests/bundle.rs` runs the recipe's assembly on the test build's
  binary and reads the bundle back: id, version, executable, icon, licences and
  notices, and that the seal verifies (also as `bundle-sign -` signs it).
- `clients/app/tests/notifications.rs` puts a window behind, asks a question in
  a second session, finds what `System::post` handed gpui's test platform, and
  delivers presses the way the platform's delegate does: Allow once answers that
  question in that session's agent, and a press with another launch's mark
  answers nothing. The screenshot tests (`tests/screenshots/sessions.rs`) cover
  the rest of the announcing through a recording poster.

What no test can do is macOS's: the permission prompt, the banner and its
buttons. A person checks those by hand, with a model configured and `/mode`
on `manual` (the app asks before a command that changes the machine or reads
beyond the workspace, and runs one that only reads inside it):

1. `just bundle`, then `open -n target/bundle/Lulu.app`. `lsappinfo list | grep
   -A2 '"Lulu"'` shows the bundle id.
2. In a scratch folder, send `Run touch bundle-check with your shell tool.` (a
   line that only reads, like `echo`, would run without a question) and, at
   once, bring another application in front (`⌘Tab`) so that the window is behind when the question
   comes (a local model answers in seconds).
3. With Notifications on (the default), Lulu asks macOS at launch whether it
   may send notifications, so the prompt is up when the window opens: choose
   Allow, and keep Lulu running until you have. (Quitting with the prompt
   open, or Don't Allow, records a refusal under the bundle id; undo it in
   System Settings › Notifications › Lulu, or from Lulu's Settings › Editor and
   notifications, whose macOS row says what macOS last answered and opens that pane.) A banner titled with the folder and the
   session says `Run a command? touch bundle-check in <folder>`, and the dock icon
   shows a `1`.
4. Hover the banner (or press Options) and press **Allow once**: the banner and
   the badge go, and in the session, when you come back, the command ran. Then
   repeat 2 and 3 for **Deny** (the turn stops, nothing ran) and for the banner
   itself (the window comes to that session with its question still up). Each
   send needs the window put behind again.
5. With a banner up, quit Lulu: the banner is taken back. With Settings › Editor
   and notifications › Notifications off, none is posted.

If nothing appears, gpui reports why through the `log` crate, which lands in
lulu's own log when `logger.enabled` is on in the config
(`~/.lulu/logs/lulu.log.<date>`): `system notification authorization failed: …`,
`… denied`, or `failed to deliver system notification: …`. The system's side is
`log show --last 2m --predicate 'process == "usernoted" AND eventMessage CONTAINS
"io.github.camiloazula.lulu"'`.

## What is built and tested where

| | Built | Tested | Audited (`just deny`, `just notices`) |
|---|---|---|---|
| macOS (`aarch64-apple-darwin`; `x86_64-apple-darwin` is audited only) | everything, `lulu` and the app | everything: `just verify`, the screenshot boards, the bundle | yes |
| Linux (`x86_64-unknown-linux-gnu`) | everything, `lulu` and the app | clippy and every test (`just lint`, `just test`); the screenshot test checks its table and `-- list` prints it, and its boards and flows are built and checked by clippy, not run (below) | yes |
| Windows (`x86_64-pc-windows-msvc`) | everything, `lulu` and the app | clippy and every test (`just lint`, `just test`); no screenshot boards | yes |

WSL runs the Linux build, and CI has no WSL runner: the drive-mount path
(`capabilities_core::guard_paths::machine_drive_mounts`) is tested by its
pure functions and by policy tests that name the mount, not on a WSL machine.

CI (`.github/workflows/ci.yml`) checks every pull request on all three, and
the first job to fail cancels the rest. Its `verify` job runs `just verify`
on a macOS runner. Its `linux` and `windows` jobs run the commands of
`just lint` and `just test`; Linux needs the libraries GPUI links (the job's
`apt-get install` line names them). On Windows the tests run lines in Git Bash
and start `git`, so they need
[Git for Windows](https://gitforwindows.org), which the runner has. A test of
what only Unix has (the OS sandbox, mode bits, signals, file symlinks) is
`cfg(unix)`. `just no-sandbox` builds the platform-without-a-sandbox path on a
Mac or Linux with `--cfg lulu_no_sandbox`
([Architecture](docs/architecture.md#the-sandbox)). What the app asks of the
system (opening an address, a folder or a file, the alert sound, the icon's
count) has an answer for each of the three platforms in
`clients/app/src/platform.rs`. On Windows the app is built and its tests run,
but nobody runs it by hand: it is exercised on macOS only. The screenshot test's
boards and flows run on macOS only.

A Mac job that GitHub has no free machine for is cancelled after 15 minutes in
the queue. `.github/workflows/restart-mac.yml` restarts that job alone, at most
four times a run, unless another job failed or a newer run of the branch
exists.

## Submitting a change

- `main` takes pull requests only.
- Commit messages describe the change and why. No tool trailers (no
  `Co-Authored-By` or "Generated with" lines) on commits or pull request
  descriptions.
- A release is a version bump pull request, a tag that is never moved, release
  notes on GitHub, and a Homebrew formula bump. Each release archive holds the
  binary it ships with
  `LICENSE-MIT`, `LICENSE-APACHE` and that binary's notices file
  (`THIRD-PARTY-NOTICES-lulu.md` for `lulu`, `THIRD-PARTY-NOTICES-lulu-app.md`
  for `lulu-app`), generated at the release commit: run `just notices-check`
  first and regenerate if it fails. Many licences, MIT included, require their
  notice to travel with a binary. The desktop app's archive is `just
  bundle-archive`, run at the tagged commit after the version bump has merged
  (above, "The app bundle": build, sign, notarize, zip): `Lulu.app` with
  `LICENSE-MIT`, `LICENSE-APACHE`, `NOTICE` and
  `THIRD-PARTY-NOTICES-lulu-app.md` beside it, and the same four files inside
  its `Resources`. It refuses to run while the notices are behind `Cargo.lock`.

## Reporting issues

Use GitHub issues for bugs and feature requests. For security vulnerabilities,
follow [SECURITY.md](SECURITY.md) instead of opening a public issue.

## License

By contributing, you agree that your contributions are dual licensed under the
MIT license and the Apache License, Version 2.0, as described in
[README.md](README.md), unless you explicitly state otherwise.
