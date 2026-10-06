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

/// Files that spawn `lulu` on purpose against the user's own home, config and
/// keyring: the manual live checks (`#[ignore]`d, they need a real model and
/// its key). Anything that runs `lulu` in a throwaway `HOME` is NOT one: the
/// Keychain is not scoped by `HOME`.
const LIVE_CHECKS: [&str; 2] = ["dogfood.rs", "live_resume.rs"];

/// The exact call every spawn needs, compared with whitespace removed so a
/// comment that merely mentions the variable, or a differently formatted call,
/// is judged on what it does.
const MEMORY_MODES: [&str; 2] = [
    r#".env("LULU_KEYRING","memory")"#,
    r#".env("LULU_KEYRING","unavailable")"#,
];

fn without_whitespace(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

/// Whether some spawn in `text` lacks the setting: one call per spawn, so a
/// second `Command::new(lulu)` cannot borrow the first one's.
fn spawns_without_memory_mode(text: &str) -> bool {
    let compact = without_whitespace(text);
    let spawns = compact.matches(r#"env!("CARGO_BIN_EXE_lulu")"#).count();
    MEMORY_MODES
        .iter()
        .map(|call| compact.matches(call).count())
        .sum::<usize>()
        < spawns
}

#[test]
fn the_guard_judges_each_spawn_by_what_it_does() {
    let good = r#"Command::new(env!("CARGO_BIN_EXE_lulu")).env("LULU_KEYRING", "memory")"#;
    assert!(!spawns_without_memory_mode(good));
    // Only a comment names the variable.
    let comment = "// set LULU_KEYRING=memory\nCommand::new(env!(\"CARGO_BIN_EXE_lulu\"))";
    assert!(spawns_without_memory_mode(comment));
    // Two spawns, one setting.
    assert!(spawns_without_memory_mode(&format!(
        "{good}\n{good}\n{}",
        r#"Command::new(env!("CARGO_BIN_EXE_lulu"))"#
    )));
    // Another value is not memory mode.
    let other = r#"Command::new(env!("CARGO_BIN_EXE_lulu")).env("LULU_KEYRING", "1")"#;
    assert!(spawns_without_memory_mode(other));
}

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
        if spawns_without_memory_mode(&text) {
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
