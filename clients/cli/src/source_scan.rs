//! Reading the clients' own source in tests: the Rust files under a folder,
//! which of them are test files, and a file's production lines. One copy,
//! used by the unit tests that scan `src` (the glyph vocabulary, the panels,
//! the steps, the theme) and by `tests/shared_words.rs`, the
//! `tests/code_standard` ratchet and the app's library (its theme's and
//! icons' scans), which include this file by path.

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

/// Whether `path` is a test file by its name or place: the file is named
/// `tests.rs` or `*_tests.rs`, or a folder above it is named `tests` or
/// `*_tests`. `path` is relative to the folder the scan walks (a crate's
/// `src`, or the repository), so the folders the checkout itself sits in
/// never count, and a crate's own `tests` folder counts when the scan walks
/// from above it.
///
/// A production file placed in such a folder would escape every scan, so
/// none is.
pub(crate) fn is_test_file(path: &Path) -> bool {
    assert!(
        path.is_relative(),
        "a path relative to the scanned folder: {}",
        path.display()
    );
    let named = |part: &std::ffi::OsStr, name: &str| {
        let part = part.to_string_lossy();
        part == name || part.ends_with(&format!("_{name}"))
    };
    path.file_name().is_some_and(|file| named(file, "tests.rs"))
        || path
            .parent()
            .is_some_and(|folders| folders.iter().any(|folder| named(folder, "tests")))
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

#[cfg(test)]
mod tests {
    use super::is_test_file;
    use std::path::Path;

    #[test]
    fn a_test_file_is_named_or_placed_as_one() {
        for test in [
            "a/tests.rs",
            "a/x_tests.rs",
            "a/tests/b.rs",
            "a/x_tests/b.rs",
        ] {
            assert!(is_test_file(Path::new(test)), "{test}");
        }
        for production in [
            "a/b.rs",
            "a/contests/b.rs",
            "a/contests.rs",
            "a/tests_b/c.rs",
        ] {
            assert!(!is_test_file(Path::new(production)), "{production}");
        }
    }
}
