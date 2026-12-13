//! Model-facing formatting: line numbers, head/tail truncation,
//! SHA-256 hashing and test-context detection. These are concerns of
//! "how the model sees the result" — not of the OS execution itself —
//! so they live in the capability layer rather than in the trait or
//! `LocalIo` impl. Any sandbox backend's tool wrappers can reuse
//! these helpers.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::Path;

use sha2::{Digest, Sha256};

pub(crate) const MAX_FILE_PREVIEW_LINES: usize = 250;
pub(crate) const LARGE_FILE_HEAD: usize = 100;
pub(crate) const LARGE_FILE_TAIL: usize = 50;

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(crate) fn sha256_hex(content: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(content);
    let bytes = h.finalize();
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(out, "{b:02x}");
    }
    out
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(crate) fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max).collect();
    out.push('…');
    out
}

/// Char budget for a single `read` excerpt, with the head/tail split applied
/// when it's exceeded. Line-based truncation ([`MAX_FILE_PREVIEW_LINES`])
/// can't bound a file with few lines but enormous ones — e.g. single-line
/// JSON like a `repo_map` dump — so this is the backstop that keeps such a
/// read from flooding the model's context window.
pub(crate) const MAX_EXCERPT_CHARS: usize = 12_000;
pub(crate) const EXCERPT_HEAD_CHARS: usize = 9_000;
const EXCERPT_TAIL_CHARS: usize = 3_000;

/// Clamp a `read` excerpt to [`MAX_EXCERPT_CHARS`] by keeping its head and tail
/// with an omitted-middle marker. Returns the text unchanged when it already fits.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(crate) fn clamp_excerpt_chars(s: &str) -> String {
    clamp_chars_with_hint(s, "narrow start_line/end_line to see more")
}

/// The clamp behind [`clamp_excerpt_chars`], with a caller-supplied hint on how
/// to see the omitted middle (a `read` narrows by line range; a `bash` output
/// narrows by re-running through `head`/`grep`).
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(crate) fn clamp_chars_with_hint(s: &str, narrow_hint: &str) -> String {
    let total = s.chars().count();
    if total <= MAX_EXCERPT_CHARS {
        return s.to_string();
    }
    let head: String = s.chars().take(EXCERPT_HEAD_CHARS).collect();
    let tail: String = s.chars().skip(total - EXCERPT_TAIL_CHARS).collect();
    let omitted = total - EXCERPT_HEAD_CHARS - EXCERPT_TAIL_CHARS;
    format!(
        "{head}\n…[{omitted} chars omitted — region is very large or a single long line; \
         {narrow_hint}]…\n{tail}"
    )
}

/// Does this file name match a test-file naming convention? Covers the Rust
/// `_test.rs`/`_tests.rs` suffix and the JS/TS `*.test.*` / `*.spec.*` family.
/// Pure string check — no disk access.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn is_test_file_name(file_rel: &str) -> bool {
    // Compare on the final path component only, so a directory like
    // `foo_tests/` doesn't count — the convention is about file names.
    let name = file_rel.rsplit(['/', '\\']).next().unwrap_or(file_rel);
    const SUFFIXES: &[&str] = &[
        "_test.rs",
        "_tests.rs",
        ".test.ts",
        ".test.tsx",
        ".test.js",
        ".spec.ts",
        ".spec.tsx",
        ".spec.js",
    ];
    SUFFIXES.iter().any(|s| name.ends_with(s))
}

/// 1-based line number of the first line in `text` whose trimmed content starts
/// with `#[cfg(test)]`, or `None` if there is none. This marks the start of the
/// test module: clippy's `items_after_test_module` is enforced workspace-wide,
/// so everything at or after this line is test code (rule 3).
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn first_cfg_test_line(text: &str) -> Option<usize> {
    text.lines()
        .position(|l| l.trim_start().starts_with("#[cfg(test)]"))
        .map(|i| i + 1)
}

/// Is `(file_rel, line)` test context, per the shared rule shared with the
/// emission side? True when ANY of:
///   1. the path contains a `tests/` segment, OR
///   2. the file name matches a test-file convention (see
///      [`is_test_file_name`]), OR
///   3. for a `.rs` file only, the cited 1-based `line` is at or after the
///      first `#[cfg(test)]` line in that file.
///
/// `file_rel` is resolved against the search root (a file root strips to its
/// parent, mirroring how hit paths are made relative) and is where rule 3
/// finds the file. Rules 1 and 2 read `judged_by`, the file's path from the
/// workspace root that holds it (`ResultPaths::judged_path`), so that the same file is judged the same
/// from whichever folder it was searched. Rule 3 reads the file; results are
/// cached in `cfg_test_cache` (keyed by the file's path under `root`, so the
/// same relative path under another folder's root is another entry) so a file
/// is read at most once per formatting pass. A file that can't be read is treated as
/// not-test-context rather than erroring.
pub(crate) fn is_test_context(
    root: &Path,
    file_rel: &str,
    judged_by: &str,
    line: usize,
    cfg_test_cache: &mut HashMap<String, Option<usize>>,
) -> bool {
    // Rule 1: a `tests/` path segment. Split on both separators so Windows-style
    // relative paths are covered too.
    if judged_by.split(['/', '\\']).any(|seg| seg == "tests") {
        return true;
    }
    // Rule 2: test-file naming convention.
    if is_test_file_name(judged_by) {
        return true;
    }
    // Rule 3 applies to `.rs` files only.
    let is_rs = Path::new(file_rel)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("rs"));
    if !is_rs {
        return false;
    }
    let first = cfg_test_cache
        .entry(root.join(file_rel).to_string_lossy().into_owned())
        .or_insert_with(|| {
            // Resolve against the same base hit paths are relative to: when the
            // search root is a single file the hit paths strip to its parent,
            // otherwise the dir root is used as-is (mirrors `search::strip_base`).
            let base = if capabilities_core::workspace_fs::metadata_nofollow(root, "search")
                .is_ok_and(|metadata| metadata.is_file())
            {
                root.parent().unwrap_or(root)
            } else {
                root
            };
            let abs = base.join(file_rel);
            capabilities_core::workspace_fs::read_to_string_nofollow(&abs, "search")
                .ok()
                .and_then(|text| first_cfg_test_line(&text))
        });
    matches!(first, Some(start) if line >= *start)
}

#[cfg(test)]
mod tests;
