//! `AGENTS.md` is the agent guide and `CLAUDE.md` is its import (`@AGENTS.md`,
//! which Claude Code follows), so the two never carry a text to keep in step.
//! The guide holds no rule: it points at `GUIDELINES.md`, the one rules file.
//! Whether its links land is `doc_links.rs`'s check.

#![expect(
    clippy::expect_used,
    reason = "test harness: a missing file should fail the test loudly"
)]

use std::path::PathBuf;

/// The text of a file at the repository root.
fn read(file: &str) -> String {
    let root: PathBuf = [env!("CARGO_MANIFEST_DIR"), "..", ".."].iter().collect();
    std::fs::read_to_string(root.join(file)).expect("an entry file at the root")
}

#[test]
fn claude_md_is_the_import_of_agents_md() {
    assert_eq!(
        read("CLAUDE.md").trim(),
        "@AGENTS.md",
        "CLAUDE.md holds the import of AGENTS.md and nothing else"
    );
}

#[test]
fn agents_md_points_at_the_guidelines() {
    let text = read("AGENTS.md");
    assert!(
        text.starts_with("# AGENTS.md\n"),
        "AGENTS.md names itself in its title"
    );
    assert!(
        text.contains("](GUIDELINES.md)"),
        "AGENTS.md links GUIDELINES.md, where the rules are"
    );
}
