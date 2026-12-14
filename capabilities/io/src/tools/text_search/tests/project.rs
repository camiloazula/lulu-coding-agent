//! A search of a project of several folders: its order, its totals and the shared limit.

use super::*;

/// A project of two folders: the primary with `src/main.rs`, the source
/// with `lib/parser.rs`. Each holds `shared_marker` and one its own.
fn project() -> (
    tempfile::TempDir,
    tempfile::TempDir,
    Vec<std::path::PathBuf>,
) {
    let (primary, source) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    for (root, file, text) in [
        (
            &primary,
            "src/main.rs",
            "fn shared_marker() {}\nfn primary_only() {}\n",
        ),
        (
            &source,
            "lib/parser.rs",
            "fn shared_marker() {}\nfn source_only() {}\n",
        ),
    ] {
        let path = root.path().join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let roots = vec![primary.path().to_path_buf(), source.path().to_path_buf()];
    (primary, source, roots)
}

/// With no `path` the primary is searched first and then each source: a
/// symbol only in the source is found by its absolute path, each folder
/// has its total, and a `path` narrows to the one folder.
#[test]
fn a_search_with_no_path_goes_on_into_the_projects_other_folders() {
    let (primary, source, roots) = project();
    let found = run_text_search_in(&roots, ts_args("source_only", false, None));
    let data = found.data.expect("hits");
    let wanted = source.path().join("lib/parser.rs");
    assert_eq!(data.count, 1);
    assert!(
        data.hits.starts_with(&format!("{}:2: ", wanted.display())),
        "{}",
        data.hits
    );
    let primary_root = primary.path();
    assert_eq!(
        data.folders,
        [
            format!("{}: 0", primary_root.display()),
            format!("{}: 1", source.path().display()),
        ],
        "a total for each folder, the primary first"
    );

    // A name both hold: the primary's line first, in its relative path.
    let both = run_text_search_in(&roots, ts_args("shared_marker", false, None))
        .data
        .expect("hits");
    let lines: Vec<&str> = both.hits.lines().collect();
    assert_eq!(lines.len(), 2, "{}", both.hits);
    assert!(lines[0].starts_with("src/main.rs:1: "), "{}", both.hits);
    assert!(
        lines[1].starts_with(&wanted.display().to_string()),
        "{}",
        both.hits
    );

    // A `path` is the one folder: the source's symbol is not in it, and
    // the result is the single-folder one (no totals by folder).
    let narrowed = run_text_search_in(&roots, ts_args("source_only", false, Some("src")))
        .data
        .expect("data");
    assert_eq!(narrowed.count, 0);
    assert!(narrowed.folders.is_empty());
    assert!(narrowed
        .zero_result_scope
        .expect("scope")
        .folders
        .is_empty());
}

/// A zero from a search of the whole project names every folder it
/// searched, the primary's first as `scanned_root`.
#[test]
fn a_zero_hit_search_names_every_folder_it_searched() {
    let (primary, source, roots) = project();
    let data = run_text_search_in(&roots, ts_args("nowhere_at_all", false, None))
        .data
        .expect("data");
    assert_eq!(data.count, 0);
    let scope = data.zero_result_scope.expect("a zero has its scope");
    let (one, two) = (
        primary.path().display().to_string(),
        source.path().display().to_string(),
    );
    assert_eq!(scope.scanned_root, one, "the field the checks read");
    assert_eq!(scope.folders, [one, two]);
    assert!(!scope.narrowed);
    let json = serde_json::to_value(&scope).unwrap();
    assert_eq!(json["folders"].as_array().map(Vec::len), Some(2));
}

/// The hit limit is shared: the primary spends it first, a folder after it
/// counts its matches and keeps none, and the capped result's `next` names
/// the folders to narrow to with their totals.
#[test]
fn the_limit_is_spent_primary_first_and_the_next_names_folders() {
    let (primary, source, roots) = project();
    let many = |n: usize| "fn capped_marker() {}\n".repeat(n);
    std::fs::write(primary.path().join("src/many.rs"), many(3)).unwrap();
    std::fs::write(source.path().join("lib/many.rs"), many(2)).unwrap();
    let mut args = ts_args("capped_marker", false, None);
    args.limit = Some(4);
    let out = run_text_search_in(&roots, args);
    let data = out.data.expect("hits");
    assert_eq!(data.count, 4, "the limit holds across folders");
    assert!(data.truncated);
    assert_eq!(data.total, Some(5));
    let mut kept = data.hits.lines();
    assert!(kept
        .by_ref()
        .take(3)
        .all(|line| line.starts_with("src/many.rs:")));
    assert!(
        kept.next()
            .unwrap()
            .starts_with(&source.path().join("lib/many.rs").display().to_string()),
        "{}",
        data.hits
    );
    let next = out.next.expect("a capped result says what to do");
    for folder in [&primary, &source] {
        let folder = folder.path().display().to_string();
        assert!(next.contains(&format!("`{folder}`")), "{next}");
    }
    assert!(next.contains("(3)") && next.contains("(2)"), "{next}");
}

/// The `[test]` marker of a hit is judged by its own file, not by a file
/// of the same relative path in another folder of the project.
#[test]
fn a_source_files_test_marker_is_its_own_not_the_primarys() {
    let (primary, source) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    for (root, text) in [
        (&primary, "fn shared_name() {}\n"),
        (
            &source,
            "fn first() {}\n#[cfg(test)]\nmod tests {\n    fn shared_name() {}\n}\n",
        ),
    ] {
        std::fs::create_dir_all(root.path().join("src")).unwrap();
        std::fs::write(root.path().join("src/lib.rs"), text).unwrap();
    }
    let roots = vec![primary.path().to_path_buf(), source.path().to_path_buf()];
    let data = run_text_search_in(&roots, ts_args("shared_name", false, None))
        .data
        .expect("hits");
    let lines: Vec<&str> = data.hits.lines().collect();
    assert_eq!(lines.len(), 2, "{}", data.hits);
    assert!(lines[0].starts_with("src/lib.rs:1: "), "{}", data.hits);
    assert!(
        lines[1].contains(":4 [test]: "),
        "the source's own test module: {}",
        data.hits
    );
}

/// A project of one folder reads as it always did: no totals by folder, no
/// list of folders in a zero.
#[test]
fn a_project_of_one_folder_reports_no_folders() {
    let (primary, _source, _roots) = project();
    let alone = vec![primary.path().to_path_buf()];
    let zero = run_text_search_in(&alone, ts_args("nowhere_at_all", false, None));
    let json: Value = serde_json::from_str(&zero.to_json()).unwrap();
    assert!(json["data"].get("folders").is_none(), "{json}");
    assert!(json["data"]["zero_result_scope"].get("folders").is_none());
    let hit = run_text_search_in(&alone, ts_args("primary_only", false, None));
    assert!(hit.data.expect("hits").folders.is_empty());
}
