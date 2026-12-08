//! The prose the model wrote this turn: the `.md`, `.markdown`, `.txt` and
//! `.rst` files it wrote or edited, through `write`, `edit` or a shell line
//! that only writes files (`cat > f << 'EOF'`, `tee f`, `echo … > f`).
//!
//! Session 1ead766d put its claims in `SECURITY_AUDIT.md` ("line-by-line
//! review of every security-relevant surface", `sandbox.rs:1-1211`) and only
//! a summary in its answer: the answer was checked, the report was not. The
//! claims pass reads what a turn added to such a file as it reads the answer.
//! Only the lines the turn added count (a file's old text is the user's), and
//! the harness never writes into the file: what it finds goes back to the
//! model, or under the answer.

use std::collections::HashMap;
use std::path::Path;

use capabilities_core::workspace_fs;

/// The extensions of a file of prose.
const PROSE_EXTENSIONS: [&str; 4] = ["md", "markdown", "txt", "rst"];

/// The largest file read for its prose.
pub(super) const MAX_PROSE_BYTES: u64 = 1024 * 1024;

/// Whether `path` names a file of prose ([`PROSE_EXTENSIONS`]).
pub(super) fn is_prose(path: &str) -> bool {
    Path::new(path)
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| PROSE_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
}

/// What a file held before the turn first wrote it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Before {
    /// No file was there: all of it is the turn's.
    Absent,
    /// The text it held.
    Text(String),
    /// It could not be read (too large, not text): its prose is not checked.
    Unknown,
}

/// The file at `path` as it is now, as [`Before`] says it.
pub(super) fn snapshot(path: &Path) -> Before {
    match workspace_fs::metadata_nofollow(path, "read prose") {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Before::Absent,
        Err(_) => Before::Unknown,
        Ok(metadata) if !metadata.is_file() || metadata.len() > MAX_PROSE_BYTES => Before::Unknown,
        Ok(_) => workspace_fs::read_to_string_nofollow(path, "read prose")
            .map_or(Before::Unknown, Before::Text),
    }
}

/// The text of the file at `path` now, if it can be read.
pub(super) fn current(path: &Path) -> Option<String> {
    match snapshot(path) {
        Before::Text(text) => Some(text),
        Before::Absent | Before::Unknown => None,
    }
}

/// The lines of `after` that `before` did not hold, with their line numbers
/// (from 1): a line is the turn's when `before` has fewer copies of it than
/// `after` has up to there. Blank lines are left out.
pub(super) fn added_lines(before: &str, after: &str) -> Vec<(usize, String)> {
    let mut old: HashMap<&str, usize> = HashMap::new();
    for line in before.lines() {
        *old.entry(line).or_default() += 1;
    }
    let mut added = Vec::new();
    for (at, line) in after.lines().enumerate() {
        match old.get_mut(line) {
            Some(count) if *count > 0 => *count -= 1,
            _ if line.trim().is_empty() => {}
            _ => added.push((at + 1, line.to_string())),
        }
    }
    added
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_lines_the_turn_added_are_its_prose() {
        let before = "# Audit\n\n**Method:** Pattern scans plus line-by-line review of every security-relevant surface.\n## Verdict\n";
        let after = "# Audit\n\n**Method:** Pattern scans plus line-by-line review of ~17 security-relevant files, and even those only in part.\n## Verdict\nNew line.\n";
        assert_eq!(
            added_lines(before, after),
            [
                (3, "**Method:** Pattern scans plus line-by-line review of ~17 security-relevant files, and even those only in part.".to_string()),
                (5, "New line.".to_string())
            ]
        );
        // A new file is all the turn's.
        assert_eq!(added_lines("", "a\n\nb").len(), 2);
        // A line written twice is the turn's the second time.
        assert_eq!(added_lines("x\n", "x\nx\n"), [(2, "x".to_string())]);
    }

    #[test]
    fn prose_is_told_by_its_extension() {
        for path in ["SECURITY_AUDIT.md", "notes.TXT", "docs/a.rst", "b.markdown"] {
            assert!(is_prose(path), "{path}");
        }
        for path in ["src/lib.rs", "README", "a.md.rs", "Cargo.toml"] {
            assert!(!is_prose(path), "{path}");
        }
    }

    #[test]
    fn a_snapshot_tells_a_missing_file_from_one_it_cannot_read() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("a.md");
        assert_eq!(snapshot(&path), Before::Absent);
        std::fs::write(&path, "text\n").expect("fixture");
        assert_eq!(snapshot(&path), Before::Text("text\n".into()));
        assert_eq!(current(&path).as_deref(), Some("text\n"));
        assert_eq!(snapshot(dir.path()), Before::Unknown);
    }
}
