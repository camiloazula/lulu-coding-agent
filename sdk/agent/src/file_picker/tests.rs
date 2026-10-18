use super::*;

fn entry(path: &str, is_dir: bool) -> FileEntry {
    FileEntry {
        rel_path: path.to_string(),
        name: path.rsplit('/').next().unwrap().to_string(),
        is_dir,
    }
}

fn tree() -> Vec<FileEntry> {
    vec![
        entry("src", true),
        entry("src/main.rs", false),
        entry("src/tui", true),
        entry("src/tui/mod.rs", false),
        entry("README.md", false),
        entry("my dir", true),
        entry("my dir/a b.md", false),
    ]
}

fn paths(entries: &[FileEntry]) -> Vec<&str> {
    entries.iter().map(|e| e.rel_path.as_str()).collect()
}

#[test]
fn scan_root_uses_the_explicit_workspace_containing_cwd() {
    let one = tempfile::tempdir().unwrap();
    let two = tempfile::tempdir().unwrap();
    let cwd = two.path().join("src");
    std::fs::create_dir(&cwd).unwrap();
    let roots = [one.path().to_path_buf(), two.path().to_path_buf()];

    assert_eq!(resolve_scan_root(&roots, &cwd), two.path().to_path_buf());
}

#[test]
fn scan_root_falls_back_to_primary_explicit_workspace_then_cwd() {
    let primary = tempfile::tempdir().unwrap();
    let detached = tempfile::tempdir().unwrap();
    let cwd = detached.path();

    assert_eq!(
        resolve_scan_root(&[primary.path().to_path_buf()], cwd),
        primary.path().to_path_buf()
    );
    assert_eq!(resolve_scan_root(&[], cwd), cwd);
}

#[test]
fn a_scan_lists_folders_first_and_skips_hidden_and_build_folders() {
    let dir = tempfile::tempdir().unwrap();
    for folder in ["src", "target", ".git", "my dir"] {
        std::fs::create_dir(dir.path().join(folder)).unwrap();
    }
    std::fs::write(dir.path().join("src/main.rs"), "").unwrap();
    std::fs::write(dir.path().join("target/out"), "").unwrap();
    std::fs::write(dir.path().join(".hidden"), "").unwrap();
    std::fs::write(dir.path().join("README.md"), "").unwrap();

    let found = scan_files(dir.path());
    assert_eq!(
        paths(&found),
        ["my dir", "src", "README.md", "src/main.rs"],
        "folders first, then the files; target, .git and dotfiles are left out"
    );
    assert!(found[0].is_dir && !found[3].is_dir);
}

#[test]
fn an_empty_query_lists_the_top_level_folders_first() {
    let found = query_files(&tree(), "", LIMIT);
    assert_eq!(paths(&found), ["my dir", "src", "README.md"]);
}

#[test]
fn a_query_ending_in_a_slash_lists_that_folder() {
    let found = query_files(&tree(), "src/", LIMIT);
    assert_eq!(paths(&found), ["src/tui", "src/main.rs"]);
    let filtered = query_files(&tree(), "src/ma", LIMIT);
    assert_eq!(paths(&filtered), ["src/main.rs"]);
    let spaced = query_files(&tree(), "my dir/", LIMIT);
    assert_eq!(paths(&spaced), ["my dir/a b.md"]);
}

#[test]
fn a_bare_query_matches_the_whole_tree_names_first_then_the_shallower() {
    let found = query_files(&tree(), "mod", LIMIT);
    assert_eq!(paths(&found), ["src/tui/mod.rs"]);
    let found = query_files(&tree(), "tui", LIMIT);
    assert_eq!(paths(&found), ["src/tui", "src/tui/mod.rs"]);
    assert_eq!(query_files(&tree(), "s", 2).len(), 2, "the limit cuts it");
}

#[test]
fn the_fragment_the_caret_is_in_is_the_mention_and_its_query() {
    assert_eq!(
        detect_at_mention("look at @src/ma", 15),
        Some((8, "src/ma".into()))
    );
    assert_eq!(detect_at_mention("look at @", 9), Some((8, String::new())));
    assert_eq!(detect_at_mention("no mention", 10), None);
    assert_eq!(
        detect_at_mention("@src/main.rs and", 16),
        None,
        "a space ends the fragment"
    );
    assert_eq!(
        detect_at_mention("@src/main.rs and", 5),
        Some((0, "src/".into())),
        "the caret inside it narrows on what is before it"
    );
    assert_eq!(detect_at_mention("@a", 0), None);
    assert_eq!(
        detect_at_mention("é @x", 4),
        Some((2, "x".into())),
        "chars, not bytes"
    );
}

#[test]
fn an_escaped_space_stays_in_the_fragment() {
    assert_eq!(
        detect_at_mention("@my\\ dir/a", 10),
        Some((0, "my dir/a".into()))
    );
    assert_eq!(detect_at_mention("@my\\ dir/ b", 11), None);
}

#[test]
fn a_row_says_where_the_query_sits_in_the_path() {
    let row = pick(&entry("src/tui/mod.rs", false), "src/mo");
    assert_eq!(row.label, "src/tui/mod.rs");
    assert_eq!(row.lead, "src/tui/".len());
    assert_eq!(row.hits, [8, 9], "after a slash, in the name");
    assert!(!row.is_dir);

    let row = pick(&entry("src/tui", true), "tui");
    assert_eq!(row.label, "src/tui/", "a folder ends in a slash");
    assert_eq!(row.hits, [4, 5, 6]);
    assert!(row.is_dir);

    let row = pick(&entry("src/main.rs", false), "");
    assert!(row.hits.is_empty(), "an empty query matches nothing bold");
    let row = pick(&entry("README.md", false), "adm");
    assert_eq!(row.lead, 0);
    assert_eq!(row.hits, [2, 3, 4], "the query whole, never letters apart");
}

#[test]
fn a_file_is_completed_as_a_mention_with_its_spaces_escaped() {
    let file = entry("my dir/a b.md", false);
    let done = complete("see @my", 4, 7, &file, true);
    assert_eq!(done.text, "see @my\\ dir/a\\ b.md ");
    assert_eq!(done.cursor, done.text.chars().count());
    assert!(!done.reopens);
    // The mention it wrote is one the loader reads.
    assert_eq!(
        capabilities_core::attach::unescape("my\\ dir/a\\ b.md"),
        "my dir/a b.md"
    );

    let tab = complete("see @my", 4, 7, &file, false);
    assert_eq!(
        tab.text, "see @my\\ dir/a\\ b.md",
        "tab leaves the caret against it"
    );
}

#[test]
fn a_folder_is_completed_with_a_slash_and_the_picker_goes_into_it() {
    let dir = entry("src", true);
    let done = complete("@s and more", 0, 2, &dir, true);
    assert_eq!(done.text, "@src/ and more");
    assert_eq!(done.cursor, 5);
    assert!(done.reopens);
}

#[test]
fn text_after_the_caret_is_kept() {
    let file = entry("README.md", false);
    let done = complete("@RE tail", 0, 3, &file, false);
    assert_eq!(done.text, "@README.md tail");
    assert_eq!(done.cursor, 10);
}
