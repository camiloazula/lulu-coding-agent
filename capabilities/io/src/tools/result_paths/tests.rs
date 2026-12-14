//! How a search writes the files it names, from the primary root, a second one, or above.

use super::*;
use capabilities_core::workspace_fs::{resolve_existing_anywhere, tool_path};

/// A tree with a primary root holding `sdk/agent/a.rs`, and a second root.
fn roots() -> (tempfile::TempDir, tempfile::TempDir, Vec<PathBuf>) {
    let primary = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    for (root, file) in [(&primary, "sdk/agent/a.rs"), (&second, "lib/b.rs")] {
        let path = root.path().join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "fn x() {}\n").unwrap();
    }
    let workspace = vec![primary.path().to_path_buf(), second.path().to_path_buf()];
    (primary, second, workspace)
}

/// The file a path names for the file tools: placed and resolved as
/// `read` does, then as the disk names it.
fn placed(workspace: &[PathBuf], named: &str) -> PathBuf {
    let placed = tool_path(&workspace[0], None, Path::new(named));
    resolve_existing_anywhere(workspace, Some(&placed))
        .unwrap()
        .path
        .canonicalize()
        .unwrap()
}

#[test]
fn a_search_of_a_sub_path_names_files_from_the_primary_root() {
    let (primary, _second, workspace) = roots();
    let root = crate::tools::resolve_path_in(&workspace, Some("sdk")).unwrap();
    let paths = ResultPaths::new(&workspace, &root);
    assert_eq!(paths.name("agent/a.rs"), "sdk/agent/a.rs");
    assert_eq!(paths.name("agent"), "sdk/agent");
    assert_eq!(paths.name("."), "sdk");
    assert_eq!(
        placed(&workspace, &paths.name("agent/a.rs")),
        primary
            .path()
            .join("sdk/agent/a.rs")
            .canonicalize()
            .unwrap(),
    );
}

#[test]
fn a_search_at_the_primary_root_is_unchanged() {
    let (_primary, _second, workspace) = roots();
    let root = crate::tools::resolve_path_in(&workspace, None).unwrap();
    let paths = ResultPaths::new(&workspace, &root);
    assert_eq!(paths.name("sdk/agent/a.rs"), "sdk/agent/a.rs");
    assert_eq!(paths.name("."), ".");
    assert_eq!(paths.name(""), ".");
}

#[test]
fn a_search_of_a_second_root_names_files_absolute() {
    let (_primary, second, workspace) = roots();
    let given = second.path().to_str().unwrap();
    let root = crate::tools::resolve_path_in(&workspace, Some(given)).unwrap();
    let paths = ResultPaths::new(&workspace, &root);
    let named = paths.name("lib/b.rs");
    assert!(Path::new(&named).is_absolute(), "{named}");
    assert!(named.ends_with("lib/b.rs"), "{named}");
    assert_eq!(
        placed(&workspace, &named),
        second.path().join("lib/b.rs").canonicalize().unwrap(),
    );
}

/// The search root is the disk's name for a place and the primary root may
/// be given by a link, or the other way round: a file under the primary
/// root is relative either way.
#[cfg(unix)]
#[test]
fn a_file_is_relative_whichever_spelling_the_root_and_the_primary_carry() {
    let (primary, _second, _workspace) = roots();
    let real = primary.path().canonicalize().unwrap();
    let alias_dir = tempfile::tempdir().unwrap();
    let alias = alias_dir.path().join("alias");
    std::os::unix::fs::symlink(&real, &alias).unwrap();
    for given in [&real, &alias] {
        let workspace = vec![given.clone()];
        for search in [Some("sdk"), Some(real.join("sdk").to_str().unwrap())] {
            let root = crate::tools::resolve_path_in(&workspace, search).unwrap();
            let paths = ResultPaths::new(&workspace, &root);
            assert_eq!(
                paths.name("agent/a.rs"),
                "sdk/agent/a.rs",
                "primary {given:?}, searched {search:?}, root {root:?}"
            );
        }
    }
}

/// A search of a file names that file as the tools take it.
#[test]
fn a_search_of_one_file_names_that_file() {
    let (_primary, _second, workspace) = roots();
    let root = crate::tools::resolve_path_in(&workspace, Some("sdk/agent/a.rs")).unwrap();
    let paths = ResultPaths::new(&workspace, &root);
    assert_eq!(paths.name("a.rs"), "sdk/agent/a.rs");
}

/// A search above the primary root reaches files on both sides of its edge.
#[test]
fn a_search_above_the_primary_root_writes_each_file_by_the_rule() {
    let (primary, _second, _workspace) = roots();
    let workspace = vec![primary.path().join("sdk")];
    let root = crate::tools::resolve_path_in(&workspace, Some("..")).unwrap();
    let paths = ResultPaths::new(&workspace, &root);
    // The tree under `sdk` is the primary root: `agent/a.rs` from there.
    let inside = paths.name("sdk/agent/a.rs");
    assert_eq!(inside, "agent/a.rs");
    let outside = std::fs::canonicalize(primary.path()).unwrap();
    std::fs::create_dir(outside.join("docs")).unwrap();
    let beside = paths.name("docs/x.md");
    assert!(Path::new(&beside).is_absolute(), "{beside}");
}
