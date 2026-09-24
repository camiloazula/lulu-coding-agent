//! Model-facing formatting: line numbers, head/tail truncation,
//! SHA-256 hashing, and key-error-line extraction. These are concerns of
//! "how the model sees the result" — not of the OS execution itself —
//! so they live in the capability layer rather than in the trait or
//! `LocalIo` impl. Any sandbox backend's tool wrappers can reuse
//! these helpers.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::path::Path;

use regex::Regex;
use sha2::{Digest, Sha256};

pub(crate) const MAX_FILE_PREVIEW_LINES: usize = 250;
pub(crate) const LARGE_FILE_HEAD: usize = 100;
pub(crate) const LARGE_FILE_TAIL: usize = 50;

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
const EXCERPT_HEAD_CHARS: usize = 9_000;
const EXCERPT_TAIL_CHARS: usize = 3_000;

/// Clamp a `read` excerpt to [`MAX_EXCERPT_CHARS`] by keeping its head and tail
/// with an omitted-middle marker. Returns the text unchanged when it already fits.
pub(crate) fn clamp_excerpt_chars(s: &str) -> String {
    clamp_chars_with_hint(s, "narrow start_line/end_line to see more")
}

/// The clamp behind [`clamp_excerpt_chars`], with a caller-supplied hint on how
/// to see the omitted middle (a `read` narrows by line range; a `bash` output
/// narrows by re-running through `head`/`grep`).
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

static KEY_PATTERNS: std::sync::OnceLock<Vec<Regex>> = std::sync::OnceLock::new();
static FALSE_POS_PATTERNS: std::sync::OnceLock<Vec<Regex>> = std::sync::OnceLock::new();

#[allow(clippy::unwrap_used, reason = "regexes are constant literals")]
fn key_patterns() -> &'static Vec<Regex> {
    KEY_PATTERNS.get_or_init(|| {
        vec![
            Regex::new(r"(?m)^\s*(?:ERROR|FAIL|FAILED|FATAL|PANIC)\b[: ].*$").unwrap(),
            Regex::new(r"(?m)^\s*(?:error|fail|failed|fatal)[:\s].*$").unwrap(),
            Regex::new(r"(?m)^.+:\d+:\d+:?\s+error\b.*$").unwrap(),
            Regex::new(r"(?m)^.+\(\d+,\d+\):\s+error\b.*$").unwrap(),
            Regex::new(r"(?m)^\s+at .+\(.+\)$").unwrap(),
            Regex::new(r"(?m)^Traceback \(.+\):$").unwrap(),
            Regex::new(r"(?m)^\s*[A-Z][a-zA-Z]*Error\b:.*$").unwrap(),
            Regex::new(r"(?m)^---\s*FAIL\b.*$").unwrap(),
        ]
    })
}

#[allow(clippy::unwrap_used, reason = "regexes are constant literals")]
fn false_pos_patterns() -> &'static Vec<Regex> {
    FALSE_POS_PATTERNS.get_or_init(|| {
        vec![
            Regex::new(r"(?i)\bno errors?\b").unwrap(),
            Regex::new(r"(?i)\b(?:errors?|failures?|warnings?)\s*:\s*0\b").unwrap(),
            Regex::new(r"(?i)\b0\s+(?:errors?|failures?|warnings?)\b").unwrap(),
        ]
    })
}

pub(crate) fn extract_key_lines(text: &str, limit: usize) -> Vec<String> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    for pattern in key_patterns() {
        for m in pattern.find_iter(text) {
            let line = m.as_str().trim().to_string();
            if line.is_empty() || seen.contains(&line) {
                continue;
            }
            if false_pos_patterns().iter().any(|p| p.is_match(&line)) {
                continue;
            }
            seen.insert(line.clone());
            out.push(line);
            if out.len() >= limit {
                return out;
            }
        }
    }
    out
}

/// Does this file name match a test-file naming convention? Covers the Rust
/// `_test.rs`/`_tests.rs` suffix and the JS/TS `*.test.*` / `*.spec.*` family.
/// Pure string check — no disk access.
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
/// parent, mirroring how hit paths are made relative). Rule 3 reads the file;
/// results are cached in `cfg_test_cache` (keyed by `file_rel`) so a file is
/// read at most once per formatting pass. A file that can't be read is treated
/// as not-test-context rather than erroring.
pub(crate) fn is_test_context(
    root: &Path,
    file_rel: &str,
    line: usize,
    cfg_test_cache: &mut HashMap<String, Option<usize>>,
) -> bool {
    // Rule 1: a `tests/` path segment. Split on both separators so Windows-style
    // relative paths are covered too.
    if file_rel.split(['/', '\\']).any(|seg| seg == "tests") {
        return true;
    }
    // Rule 2: test-file naming convention.
    if is_test_file_name(file_rel) {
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
        .entry(file_rel.to_string())
        .or_insert_with(|| {
            // Resolve against the same base hit paths are relative to: when the
            // search root is a single file the hit paths strip to its parent,
            // otherwise the dir root is used as-is (mirrors `engine::strip_base`).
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
mod tests {
    use super::*;

    #[test]
    fn clamp_leaves_small_excerpt_unchanged() {
        let s = "short content";
        assert_eq!(clamp_excerpt_chars(s), s);
    }

    #[test]
    fn clamp_bounds_a_huge_single_line() {
        // One enormous line (the repo_map / single-line-JSON case).
        let s = "x".repeat(MAX_EXCERPT_CHARS * 3);
        let out = clamp_excerpt_chars(&s);
        assert!(out.chars().count() < s.chars().count());
        assert!(out.contains("chars omitted"));
        assert!(out.contains("narrow start_line/end_line"));
    }

    #[test]
    fn test_file_name_conventions() {
        assert!(is_test_file_name("foo_test.rs"));
        assert!(is_test_file_name("foo_tests.rs"));
        assert!(is_test_file_name("a/b/widget.test.ts"));
        assert!(is_test_file_name("widget.test.tsx"));
        assert!(is_test_file_name("widget.test.js"));
        assert!(is_test_file_name("widget.spec.ts"));
        assert!(is_test_file_name("widget.spec.tsx"));
        assert!(is_test_file_name("widget.spec.js"));
        // Production names — and a directory that merely contains "tests" in its
        // name must not match on the file-name rule.
        assert!(!is_test_file_name("foo.rs"));
        assert!(!is_test_file_name("contest.rs"));
        assert!(!is_test_file_name("my_tests/foo.rs"));
    }

    #[test]
    fn first_cfg_test_line_finds_indented_attr() {
        let src = "fn a() {}\n    #[cfg(test)]\n    mod tests {}\n";
        assert_eq!(first_cfg_test_line(src), Some(2));
        assert_eq!(first_cfg_test_line("fn a() {}\n"), None);
    }

    #[test]
    fn is_test_context_path_segment_no_disk() {
        // Rule 1: a `tests/` segment is test context regardless of line or
        // whether the file exists — pure path heuristic, no read needed.
        let mut cache = HashMap::new();
        assert!(is_test_context(
            Path::new("/nonexistent"),
            "crates/x/tests/foo.rs",
            1,
            &mut cache,
        ));
    }

    #[test]
    fn is_test_context_naming_no_disk() {
        // Rule 2: a `_test.rs` name is test context without a read.
        let mut cache = HashMap::new();
        assert!(is_test_context(
            Path::new("/nonexistent"),
            "src/foo_test.rs",
            1,
            &mut cache,
        ));
    }

    #[test]
    fn is_test_context_cfg_test_line_in_this_crate() {
        // Rule 3: use this crate's own `format.rs`, which has a `#[cfg(test)]`
        // module, as the fixture. A line inside the test module is test
        // context; line 1 (the module doc comment) is not. The crate manifest
        // dir is the search root; the hit path is relative to it.
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let rel = "src/format.rs";
        let abs = root.join(rel);
        let text = std::fs::read_to_string(&abs).unwrap();
        let cfg = first_cfg_test_line(&text).expect("format.rs has a #[cfg(test)] module");

        let mut cache = HashMap::new();
        assert!(
            is_test_context(root, rel, cfg, &mut cache),
            "the #[cfg(test)] line itself is test context"
        );
        assert!(
            is_test_context(root, rel, cfg + 1, &mut cache),
            "a line after #[cfg(test)] is test context"
        );
        assert!(
            !is_test_context(root, rel, 1, &mut cache),
            "line 1 (doc comment) is production code"
        );
        // The cache memoized the first-cfg-test line for this file.
        assert_eq!(cache.get(rel), Some(&Some(cfg)));
    }

    #[test]
    fn is_test_context_missing_file_is_not_test() {
        // A `.rs` file that can't be read falls through rules 1/2 and rule 3
        // can't apply → not test context, and no panic.
        let mut cache = HashMap::new();
        assert!(!is_test_context(
            Path::new(env!("CARGO_MANIFEST_DIR")),
            "src/does-not-exist-xyz.rs",
            999,
            &mut cache,
        ));
        // Cached as `None` so a re-query doesn't re-read.
        assert_eq!(cache.get("src/does-not-exist-xyz.rs"), Some(&None));
    }
}
