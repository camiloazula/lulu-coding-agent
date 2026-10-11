//! `CLAUDE.md` and `AGENTS.md` are the same short entry point for two
//! profiles, so they carry one text and differ only in their title line. A
//! change to one that misses the other fails here instead of drifting.

#![allow(
    clippy::expect_used,
    reason = "test harness: a missing file should fail the test loudly"
)]

use std::path::PathBuf;

/// The file's text after its title line.
fn body(file: &str) -> String {
    let root: PathBuf = [env!("CARGO_MANIFEST_DIR"), "..", ".."].iter().collect();
    let text = std::fs::read_to_string(root.join(file)).expect("an entry file at the root");
    let (title, body) = text.split_once('\n').expect("a title line");
    assert_eq!(
        title,
        format!("# {file}"),
        "{file} names itself in its title"
    );
    body.to_string()
}

#[test]
fn the_two_entry_files_carry_one_text() {
    assert_eq!(
        body("CLAUDE.md"),
        body("AGENTS.md"),
        "CLAUDE.md and AGENTS.md differ below their title; edit both"
    );
}
