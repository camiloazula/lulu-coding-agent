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
| `just verify` | `cargo fmt --all --check`, the clippy gate (zero warnings), and the tests, `--all-features --locked`, on every package but the desktop app |
| `just msrv` | a `cargo check` on Rust 1.95, of every package but the desktop app |
| `just deny` | the dependency gates in `deny.toml`: permissive licences only, crates.io only, no RustSec advisories |
| `just notices-check` | both notices files match `Cargo.lock`: fails when a dependency was added, removed or bumped without `just notices` (needs `cargo-about`) |
| `just coverage` | line coverage of every package but the desktop app, against the floor in the `justfile` (`--fail-under-lines`, mirrored in `.github/workflows/coverage.yml`); raise both as coverage lands, never lower them to pass |
| `just clippy-app` | the clippy gate on the desktop app (`clients/app`), zero warnings |
| `just test-app` | the desktop app's tests: its unit tests and the headless screenshot test (macOS), which renders each board of [app.md](docs/design/app.md) §11 from a scripted session, dark and light, into `target/screenshots/` and fails when one differs from its reference in `docs/design/app-screens/`, runs a live turn against a loopback fake model, and scrolls a 2,000-step session |

Run `cargo lint` on its own first: a lint error is cheaper to find before the
long test build than after it.

The recipes name their packages with `-p` and never build the whole
workspace: the desktop app (`lulu-app`, `clients/app`) is drawn by GPUI, which
takes minutes and a Mac to compile, so the TUI and ACP gates never pay for it.
`core` in the `justfile` lists every other package (`clients/cli/tests/architecture.rs`
fails when a new crate is missing from it), and `cargo lint` leaves the app out
too. A change to the app also runs `just clippy-app` and `just test-app`; a
change that touches `sdk/` or `capabilities/` runs them as well, since the app
builds on both. `just deny` audits the whole dependency graph, the app's
included.

`just deny` and `just coverage` need tools `just verify` does not. Install them
once:

```sh
cargo install cargo-deny                                  # for just deny
cargo install cargo-about --locked --version 0.9.2  # for just notices and notices-check
cargo install cargo-llvm-cov                              # for just coverage
rustup component add llvm-tools-preview                   # for just coverage
```

Other recipes:

- `just run-app` opens the desktop app on the configured model (`LULU_HOME`
  and `LULU_KEYRING` work as for `lulu`). `just bundle` wraps it as `Lulu.app`
  (below, "The app bundle").
- `just notices` writes `THIRD-PARTY-NOTICES-lulu.md` and
  `THIRD-PARTY-NOTICES-lulu-app.md`, the licences of the crates each shipped
  binary (`lulu`, `lulu-app`) is built from. Run it after a dependency change
  and commit both files. They need `cargo install cargo-about --locked --version 0.9.2`.

- `just screenshots` regenerates the README's tour and stills from the headless
  UI tests.
- `just dogfood` and `just promptbench` check a real model, so they are not part
  of the gates; see [weak-model guards](docs/design/weak-model-guards.md).
- A change to what the terminal UI draws updates its golden screens: run
  `cargo test -p lulu --all-features -- --ignored bless_the_golden_screens` and
  read the diff before committing it.
- A change to what the desktop app draws updates its references: run
  `cargo test -p lulu-app --test screenshots -- bless` and read the PNG diff
  before committing it.

## The app bundle

`just bundle` builds `lulu-app` in release and wraps it in
`target/bundle/Lulu.app` (macOS only; it needs Xcode's command line tools for
`sips`, `iconutil`, `plutil` and `vtool`). `[profile.release]` in `Cargo.toml`
is thin LTO, one codegen unit and `strip`, as Coco's is. The bundle holds:

- `Contents/Info.plist`, from `clients/app/bundle/Info.plist`: the bundle id
  `io.github.camiloazula.lulu`, the workspace's version, the minimum system
  version the binary was linked for. The system keeps a person's notification
  choice under the id, so changing it asks everyone again.
- `Contents/Resources/Lulu.icns`, made from `clients/app/assets/icon.png`
  (1024 px; `icon.svg` is its source and the LULU mark of `docs/`). Change the
  SVG, render it again to a transparent 1024 px PNG, and commit both.
- `Contents/Resources/` also holds `LICENSE-MIT`, `LICENSE-APACHE`, `NOTICE` and
  `THIRD-PARTY-NOTICES-lulu-app.md`.

The bundle is unsigned: it carries only the linker's ad hoc signature, which
does not cover the Info.plist (`codesign --verify` says so). Gatekeeper refuses
such a bundle once a browser has quarantined it (allow it under System Settings ›
Privacy & Security, or `xattr -dr com.apple.quarantine Lulu.app`); one built on
your machine is not quarantined and opens as it is. For a release,
with a "Developer ID Application" identity in the keychain (`security
find-identity -v -p codesigning`) and a notarytool profile made once with
`xcrun notarytool store-credentials`:

```bash
just bundle
just bundle-sign "Developer ID Application: Name (TEAMID)"
just bundle-notarize profile-name
just bundle-archive
```

`bundle-sign` signs with the hardened runtime and a secure timestamp and
verifies the seal (`-` as the identity signs ad hoc, which is what the bundle
test does). `bundle-notarize` submits the bundle, waits for Apple's verdict and
staples the ticket. `bundle-archive` runs `notices-check` first and writes
`target/bundle/lulu-app-v<version>-<target>.zip`: `Lulu.app` with `LICENSE-MIT`,
`LICENSE-APACHE`, `NOTICE` and `THIRD-PARTY-NOTICES-lulu-app.md` beside it.
No identity exists yet, so signing and notarization have not been run; `just
bundle-sign -` and the archive have.

### Notifications from the bundle

gpui delivers a system notification only to a process that has a bundle id, so
a build run with `cargo run` shows the in-window card and nothing else. From
the bundle, a question in a session that is not in front (or with the window
behind) is posted with **Allow once**, **Deny** and the body, which opens the
session; the dock icon carries the count of sessions waiting. What is checked
without a person is in `just test-app`:

- `clients/app/tests/bundle.rs` runs the recipe's assembly on the test build's
  binary and reads the bundle back: id, version, executable, icon, licences and
  notices, and that `codesign` takes a seal over it.
- the screenshot tests (`tests/screenshots/sessions.rs`) post a question
  through a recording poster and press its buttons: Allow once and Deny answer
  that question and no later one, and the badge follows.

The system's part cannot be pressed by a test: the first notification asks
macOS for permission, and the banner's buttons belong to Notification Center,
which a test can reach only through Accessibility access. So, by hand, with a
model configured and `/mode` on `default` (the app asks before a command):

1. `just bundle`, then `open -n target/bundle/Lulu.app`. Run `lsappinfo list |
   grep -A2 '"Lulu"'`: the bundle id is `io.github.camiloazula.lulu`.
2. In the window, `⌘N` for a second session, and send the first one: `Run
   echo bundle-check with your shell tool.` Then bring another application in
   front, or click the second session in the sidebar, before it answers.
3. macOS asks whether Lulu may send notifications; choose Allow. (Declined, it
   is System Settings › Notifications › Lulu.) A banner appears titled with the
   folder and the session, saying `Run a command? echo bundle-check in <folder>`,
   and the dock icon shows a `1`.
4. Hover the banner (or Options) and press **Allow once**: the banner goes, the
   badge goes, and in the session the command ran and the turn finished. Send
   the prompt again and press **Deny**: the turn stops, nothing ran. Send it a
   third time and click the banner itself: the window comes to that session with
   its question still up (answering it there does the same as the button).
5. With Settings › Editor and notifications › Notifications off, none of this is posted.

## Submitting a change

- `main` takes pull requests only.
- Commit messages describe the change and why. No tool trailers (no
  `Co-Authored-By` or "Generated with" lines) on commits or pull request
  descriptions.
- Nothing is released yet. When there is a release, it is a version bump pull
  request, a tag that is never moved, release notes on GitHub, and a Homebrew
  formula bump. Each release archive holds the binary it ships with
  `LICENSE-MIT`, `LICENSE-APACHE` and that binary's notices file
  (`THIRD-PARTY-NOTICES-lulu.md` for `lulu`, `THIRD-PARTY-NOTICES-lulu-app.md`
  for `lulu-app`), generated at the release commit: run `just notices-check`
  first and regenerate if it fails. Many licences, MIT included, require their
  notice to travel with a binary. The desktop app's archive is `just
  bundle-archive` (above, "The app bundle": build, sign, notarize, zip): `Lulu.app`
  with `LICENSE-MIT`, `LICENSE-APACHE`, `NOTICE` and
  `THIRD-PARTY-NOTICES-lulu-app.md` beside it, and the same four files inside
  its `Resources`. It refuses to run while the notices are behind `Cargo.lock`.

## Reporting issues

Use GitHub issues for bugs and feature requests. For security vulnerabilities,
follow [SECURITY.md](SECURITY.md) instead of opening a public issue.

## License

By contributing, you agree that your contributions are dual licensed under the
MIT license and the Apache License, Version 2.0, as described in
[README.md](README.md), unless you explicitly state otherwise.
