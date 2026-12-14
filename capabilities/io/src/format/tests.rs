//! Clamping an excerpt, and what makes a path or a line test code, with no disk.

#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
        "sdk/x/tests/foo.rs",
        "sdk/x/tests/foo.rs",
        1,
        &mut cache,
    ));
    // Rules 1 and 2 read the path the result shows, not the engine's: the
    // same file is judged by it whichever folder was searched.
    assert!(is_test_context(
        Path::new("/nonexistent"),
        "golden/x.rs",
        "capabilities/io/tests/golden/x.rs",
        1,
        &mut cache,
    ));
    assert!(!is_test_context(
        Path::new("/nonexistent"),
        "tests/x.txt",
        "src/x.txt",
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
        is_test_context(root, rel, rel, cfg, &mut cache),
        "the #[cfg(test)] line itself is test context"
    );
    assert!(
        is_test_context(root, rel, rel, cfg + 1, &mut cache),
        "a line after #[cfg(test)] is test context"
    );
    assert!(
        !is_test_context(root, rel, rel, 1, &mut cache),
        "line 1 (doc comment) is production code"
    );
    // The cache memoized the first-cfg-test line for this file.
    let key = root.join(rel).to_string_lossy().into_owned();
    assert_eq!(cache.get(&key), Some(&Some(cfg)));
}

#[test]
fn is_test_context_missing_file_is_not_test() {
    // A `.rs` file that can't be read falls through rules 1/2 and rule 3
    // can't apply → not test context, and no panic.
    let mut cache = HashMap::new();
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    assert!(!is_test_context(
        root,
        "src/does-not-exist-xyz.rs",
        "src/does-not-exist-xyz.rs",
        999,
        &mut cache,
    ));
    // Cached as `None` so a re-query doesn't re-read.
    let key = root.join("src/does-not-exist-xyz.rs");
    assert_eq!(cache.get(key.to_string_lossy().as_ref()), Some(&None));
}
