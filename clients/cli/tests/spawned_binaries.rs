//! Guard: a test that spawns the real `lulu` must keep it away from the user's
//! OS keyring.
//!
//! On macOS the Keychain is not scoped by `HOME`, and the boot migrates an
//! older config's plaintext keys into the keyring, so a spawned `lulu` run
//! without `LULU_KEYRING=memory` would read (and overwrite) the developer's own
//! provider keys. Every test file that spawns the binary must say so.

#![allow(
    clippy::expect_used,
    reason = "test setup: a failed step should fail the test loudly"
)]

use std::path::Path;

/// Files that spawn `lulu` on purpose against the user's own config and
/// keyring: the manual live checks (`#[ignore]`d, they need a real model and
/// its key).
const LIVE_CHECKS: [&str; 3] = ["dogfood.rs", "live_resume.rs", "promptbench/main.rs"];

fn rust_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("read the tests directory") {
        let path = entry.expect("a directory entry").path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn spawned_binaries_never_touch_the_real_keyring() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let mut files = Vec::new();
    rust_files(&dir, &mut files);
    let guard = Path::new(file!()).file_name().expect("this file's name");
    let mut offenders = Vec::new();
    let mut checked = 0;
    for path in files {
        if path.file_name() == Some(guard) {
            continue;
        }
        let text = std::fs::read_to_string(&path).expect("read a test file");
        if !text.contains("CARGO_BIN_EXE_lulu") {
            continue;
        }
        let relative = path
            .strip_prefix(&dir)
            .expect("under the tests directory")
            .to_string_lossy()
            .replace('\\', "/");
        if LIVE_CHECKS.contains(&relative.as_str()) {
            continue;
        }
        checked += 1;
        if !text.contains("LULU_KEYRING") {
            offenders.push(relative);
        }
    }
    assert!(
        checked >= 4,
        "the guard found too few spawning tests: {checked}"
    );
    assert!(
        offenders.is_empty(),
        "these tests spawn `lulu` without LULU_KEYRING=memory and could touch the \
         real OS keyring: {offenders:?}"
    );
}
