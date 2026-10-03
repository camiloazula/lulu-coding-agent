//! Reading the clients' own source in tests: the Rust files under a folder
//! and a file's production lines. One copy, used by the unit tests that scan
//! `src` (the glyph vocabulary, the panels, the steps, the theme) and by
//! `tests/shared_words.rs`, which includes this file by path.

use std::path::{Path, PathBuf};

/// Every `.rs` file under `dir`, recursively, into `found`.
pub(crate) fn rust_files(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("a source folder") {
        let path = entry.expect("a folder entry").path();
        if path.is_dir() {
            rust_files(&path, found);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            found.push(path);
        }
    }
}

/// The production lines of a source file, numbered from 1: comments are
/// skipped, a line's trailing ` // ` comment is cut, and the file ends at its
/// inline `#[cfg(test)] mod … {` block.
pub(crate) fn production_lines(source: &str) -> Vec<(usize, &str)> {
    let lines: Vec<&str> = source.lines().collect();
    let mut out = Vec::new();
    for (at, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        let next = lines.get(at + 1).map_or("", |next| next.trim());
        if trimmed == "#[cfg(test)]" && next.starts_with("mod ") && next.ends_with('{') {
            break;
        }
        if trimmed.starts_with("//") {
            continue;
        }
        out.push((at + 1, line.split(" // ").next().unwrap_or(line)));
    }
    out
}
