//! The answer's prose: file names that become links, clicks on them, the footer's count.

use super::*;

fn workspace() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("src")).unwrap();
    std::fs::write(dir.path().join("src/lib.rs"), "").unwrap();
    std::fs::write(dir.path().join("README.md"), "").unwrap();
    dir
}

fn linked(text: &str, dir: &Path) -> Linked {
    linkify(text, dir, &mut HashSet::new())
}

#[test]
fn a_code_span_that_names_a_file_of_the_workspace_becomes_a_link() {
    let dir = workspace();
    let own = dunce::canonicalize(dir.path()).unwrap();
    let text = "See `src/lib.rs` and `README.md:12`, not `self.state` or `src/gone.rs`.\n";
    let done = linked(text, &own);
    assert_eq!(
        done.text,
        "See [`src/lib.rs`](lulu-file:src/lib.rs) and [`README.md:12`](lulu-file:README.md:12), not `self.state` or `src/gone.rs`.\n"
    );
    let mut paths: Vec<&str> = done.paths.iter().map(String::as_str).collect();
    paths.sort_unstable();
    assert_eq!(paths, ["README.md", "src/lib.rs"], "the files it linked");
}

#[test]
fn a_click_follows_only_a_link_the_answer_made_and_keeps_its_line() {
    let paths: HashSet<String> = ["src/lib.rs".to_string()].into();
    assert_eq!(file_link("src/lib.rs", &paths), Some(("src/lib.rs", None)));
    assert_eq!(
        file_link("src/lib.rs:42", &paths),
        Some(("src/lib.rs", Some(42)))
    );
    assert_eq!(
        file_link("/etc/hosts", &paths),
        None,
        "the model's own link"
    );
    assert_eq!(file_link("/etc/hosts:1", &paths), None);
    assert_eq!(
        file_link("src/lib.rs:0", &paths),
        Some(("src/lib.rs", None))
    );
    let huge = format!("src/lib.rs:{}0", usize::MAX);
    assert_eq!(file_link(&huge, &paths), Some(("src/lib.rs", None)));
}

#[test]
fn a_span_outside_the_workspace_or_a_folder_is_not_a_link() {
    let dir = workspace();
    let own = dunce::canonicalize(dir.path()).unwrap();
    let done = linked(
        "`/etc/hosts` `../x.rs` `src/` `/Applications/Calculator.app`\n",
        &own,
    );
    assert!(done.paths.is_empty(), "{:?}", done.paths);
    assert!(!done.text.contains("lulu-file"));
}

#[test]
fn a_file_found_once_is_not_asked_for_again() {
    let dir = workspace();
    let own = dunce::canonicalize(dir.path()).unwrap();
    let mut known = HashSet::new();
    let _ = linkify("`src/lib.rs`\n", &own, &mut known);
    std::fs::remove_file(own.join("src/lib.rs")).unwrap();
    let again = linkify("`src/lib.rs` more\n", &own, &mut known);
    assert!(
        again.text.contains("lulu-file:src/lib.rs"),
        "{}",
        again.text
    );
}

#[test]
fn fenced_code_and_open_spans_are_left_as_they_are() {
    let dir = workspace();
    let own = dunce::canonicalize(dir.path()).unwrap();
    let fenced = "```\n`src/lib.rs`\n```\nafter `src/lib.rs`\n";
    let done = linked(fenced, &own);
    assert!(
        done.text.starts_with("```\n`src/lib.rs`\n```\n"),
        "{}",
        done.text
    );
    assert!(done
        .text
        .ends_with("after [`src/lib.rs`](lulu-file:src/lib.rs)\n"));
    assert_eq!(
        linked("an open `src/lib.rs span\n", &own).text,
        "an open `src/lib.rs span\n"
    );
}

#[test]
fn the_footer_counts_files_in_the_singular_too() {
    assert_eq!(files_changed(1), "1 file changed");
    assert_eq!(files_changed(2), "2 files changed");
}
