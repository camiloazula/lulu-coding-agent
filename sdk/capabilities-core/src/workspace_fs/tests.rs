use super::*;
use std::time::{Duration, Instant};

#[cfg(unix)]
use std::os::unix::fs::symlink;

#[cfg(unix)]
#[test]
fn ensure_dir_rejects_symlinked_component() {
    let workspace = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    symlink(outside.path(), workspace.path().join(".lulu")).unwrap();

    let error =
        ensure_dir_nofollow(workspace.path(), Path::new(".lulu/sessions/s1"), "test").unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
}

#[cfg(unix)]
#[test]
fn open_file_rejects_symlinked_target() {
    let workspace = tempfile::tempdir().unwrap();
    let outside = tempfile::NamedTempFile::new().unwrap();
    std::fs::create_dir_all(workspace.path().join(".lulu/sessions/s1")).unwrap();
    symlink(
        outside.path(),
        workspace.path().join(".lulu/sessions/s1/events.jsonl"),
    )
    .unwrap();

    let error = open_file_nofollow(
        workspace.path(),
        Path::new(".lulu/sessions/s1/events.jsonl"),
        "test",
    )
    .unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
}

#[test]
fn list_dir_lists_only_safe_child_directories() {
    let workspace = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(workspace.path().join(".agents/skills/a")).unwrap();
    std::fs::create_dir_all(workspace.path().join(".agents/skills/b")).unwrap();
    std::fs::write(workspace.path().join(".agents/skills/not-dir"), "x").unwrap();

    let dirs = list_dir_nofollow(workspace.path(), Path::new(".agents/skills"), "test").unwrap();
    let names: Vec<String> = dirs
        .iter()
        .filter_map(|path| path.file_name().and_then(|name| name.to_str()))
        .map(String::from)
        .collect();
    assert_eq!(names, ["a", "b"]);
}

#[cfg(unix)]
#[test]
fn list_dir_rejects_symlinked_subdir_by_omission() {
    let workspace = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(workspace.path().join(".agents/skills/real")).unwrap();
    symlink(outside.path(), workspace.path().join(".agents/skills/link")).unwrap();

    let dirs = list_dir_nofollow(workspace.path(), Path::new(".agents/skills"), "test").unwrap();
    let names: Vec<String> = dirs
        .iter()
        .filter_map(|path| path.file_name().and_then(|name| name.to_str()))
        .map(String::from)
        .collect();
    assert_eq!(names, ["real"]);
}

#[test]
fn resolve_existing_selects_the_containing_workspace_root() {
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    std::fs::write(second.path().join("file.rs"), "fn main() {}\n").unwrap();

    let resolved = resolve_existing(
        &[first.path().to_path_buf(), second.path().to_path_buf()],
        Some(&second.path().join("file.rs")),
    )
    .unwrap();

    assert_eq!(resolved.root, second.path());
    assert_eq!(resolved.path, second.path().join("file.rs"));
}

/// A later root that is not there (a project's source on a disk not mounted)
/// grants nothing and breaks nothing: the first root still resolves, and a
/// path under the missing one is outside. A missing first root still fails.
#[test]
fn a_missing_later_root_is_left_out() {
    let first = tempfile::tempdir().unwrap();
    std::fs::write(first.path().join("file.rs"), "fn main() {}\n").unwrap();
    // Beside the first root, never inside it: a path under it must not be
    // allowed by the first root instead.
    let elsewhere = tempfile::tempdir().unwrap();
    let missing = elsewhere.path().join("gone");
    let roots = [first.path().to_path_buf(), missing.clone()];

    let resolved = resolve_existing(&roots, Some(Path::new("file.rs"))).unwrap();
    assert_eq!(resolved.root, first.path());
    assert!(resolve_workspace_candidate(&roots, Path::new("new.rs")).is_ok());

    let error = resolve_workspace_candidate(&roots, &missing.join("x.rs")).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
    let error = resolve_existing(&roots, Some(&missing.join("x.rs"))).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);

    assert!(resolve_existing(&[missing, first.path().to_path_buf()], None).is_err());
}

#[cfg(unix)]
#[test]
fn resolve_existing_rejects_symlink_target_even_when_it_points_inside() {
    let workspace = tempfile::tempdir().unwrap();
    std::fs::write(workspace.path().join("real.txt"), "safe").unwrap();
    symlink(
        workspace.path().join("real.txt"),
        workspace.path().join("link.txt"),
    )
    .unwrap();

    let error = resolve_existing(
        &[workspace.path().to_path_buf()],
        Some(Path::new("link.txt")),
    )
    .unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
}

#[test]
fn workspace_walker_handles_a_single_file_root() {
    let workspace = tempfile::tempdir().unwrap();
    let file = workspace.path().join("only.rs");
    std::fs::write(&file, "fn only() {}\n").unwrap();

    let entries: Vec<WalkEntry> = walk_nofollow(&file, &WalkOptions::default())
        .unwrap()
        .collect::<std::io::Result<_>>()
        .unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].relative, Path::new("only.rs"));
    assert_eq!(entries[0].kind, WalkEntryKind::File);
}

#[test]
fn workspace_walker_respects_gitignore_outside_a_git_repository() {
    let workspace = tempfile::tempdir().unwrap();
    std::fs::write(workspace.path().join(".gitignore"), "ignored.rs\n").unwrap();
    std::fs::write(workspace.path().join("ignored.rs"), "ignored\n").unwrap();
    std::fs::write(workspace.path().join("included.rs"), "included\n").unwrap();

    let entries: Vec<WalkEntry> = walk_nofollow(workspace.path(), &WalkOptions::default())
        .unwrap()
        .collect::<std::io::Result<_>>()
        .unwrap();
    assert!(entries
        .iter()
        .any(|entry| entry.path == workspace.path().join("included.rs")));
    assert!(entries
        .iter()
        .all(|entry| entry.path != workspace.path().join("ignored.rs")));
}

#[test]
fn workspace_walker_respects_entry_bounds() {
    let workspace = tempfile::tempdir().unwrap();
    std::fs::write(workspace.path().join("one.rs"), "one\n").unwrap();
    std::fs::write(workspace.path().join("two.rs"), "two\n").unwrap();
    std::fs::write(workspace.path().join("three.rs"), "three\n").unwrap();

    let entries: Vec<WalkEntry> = walk_nofollow(
        workspace.path(),
        &WalkOptions {
            max_entries: Some(2),
            ..WalkOptions::default()
        },
    )
    .unwrap()
    .collect::<std::io::Result<_>>()
    .unwrap();
    assert_eq!(entries.len(), 2);
}

#[cfg(unix)]
#[test]
fn workspace_walker_omits_symlinked_files_and_directories() {
    let workspace = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("secret.txt"), "secret").unwrap();
    symlink(
        outside.path().join("secret.txt"),
        workspace.path().join("file-link"),
    )
    .unwrap();
    symlink(outside.path(), workspace.path().join("dir-link")).unwrap();
    std::fs::write(workspace.path().join("real.txt"), "real").unwrap();

    let entries: Vec<WalkEntry> = walk_nofollow(workspace.path(), &WalkOptions::default())
        .unwrap()
        .collect::<std::io::Result<_>>()
        .unwrap();
    let names: Vec<_> = entries
        .iter()
        .filter_map(|entry| entry.path.file_name())
        .collect();
    assert!(names.contains(&std::ffi::OsStr::new("real.txt")));
    assert!(!names.contains(&std::ffi::OsStr::new("file-link")));
    assert!(!names.contains(&std::ffi::OsStr::new("dir-link")));
}

/// A repository as git lays it out: `<dir>/.git` is a folder holding a
/// `config` and a `worktrees` folder. Returns the common git directory, as
/// git writes it into a pointer: its real path.
fn repository(dir: &Path, config: &str) -> PathBuf {
    let common = dir.join(".git");
    std::fs::create_dir_all(common.join("worktrees")).unwrap();
    std::fs::write(common.join("config"), config).unwrap();
    common.canonicalize().unwrap()
}

const WORKING_TREE: &str = "[core]\n\tbare = false\n";
const BARE: &str = "[core]\n\tbare = true\n";

/// A linked worktree of `common` at `dir`, as `git worktree add` lays it out:
/// the admin folder `<common>/worktrees/<name>` with its `commondir` and the
/// `gitdir` naming the checkout back, and in `dir` a `.git` file pointing at
/// it and a file `marker.rs`.
fn add_worktree(common: &Path, dir: &Path, name: &str) {
    let admin = common.join("worktrees").join(name);
    std::fs::create_dir_all(&admin).unwrap();
    std::fs::write(admin.join("commondir"), "../..\n").unwrap();
    std::fs::write(
        admin.join("gitdir"),
        format!("{}\n", dir.join(".git").display()),
    )
    .unwrap();
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join(".git"), format!("gitdir: {}\n", admin.display())).unwrap();
    std::fs::write(dir.join("marker.rs"), "fn marker() {}\n").unwrap();
}

fn walked(root: &Path, options: &WalkOptions) -> Vec<PathBuf> {
    walk_nofollow(root, options)
        .unwrap()
        .collect::<std::io::Result<Vec<_>>>()
        .unwrap()
        .into_iter()
        .map(|entry| entry.path)
        .collect()
}

fn reaches(paths: &[PathBuf], inside: &Path) -> bool {
    paths.iter().any(|path| path.starts_with(inside))
}

/// The two ways a caller can open the walk up: both still hide a worktree.
fn wide_open() -> WalkOptions {
    WalkOptions {
        include_hidden: true,
        standard_filters: false,
        ..WalkOptions::default()
    }
}

#[test]
fn the_walk_hides_a_worktree_of_the_repository_it_is_in() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    let common = repository(root, WORKING_TREE);
    std::fs::write(root.join("main.rs"), "fn main() {}\n").unwrap();
    add_worktree(&common, &root.join("copies/one"), "one");
    // A pointer written relative to its file leads to the same folder.
    add_worktree(&common, &root.join("copies/rel"), "rel");
    std::fs::write(
        root.join("copies/rel/.git"),
        "gitdir: ../../.git/worktrees/rel\n",
    )
    .unwrap();

    for options in [WalkOptions::default(), wide_open()] {
        let paths = walked(root, &options);
        assert!(paths.contains(&root.join("main.rs")));
        assert!(paths.contains(&root.join("copies")));
        assert!(!reaches(&paths, &root.join("copies/one")), "{paths:?}");
        assert!(!reaches(&paths, &root.join("copies/rel")), "{paths:?}");
    }
}

#[test]
fn the_walk_from_a_subfolder_of_a_checkout_hides_its_worktrees() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    let common = repository(root, WORKING_TREE);
    add_worktree(&common, &root.join("src/copies/one"), "one");
    std::fs::write(root.join("src/lib.rs"), "fn lib() {}\n").unwrap();

    let paths = walked(&root.join("src"), &WalkOptions::default());
    assert!(paths.contains(&root.join("src/lib.rs")));
    assert!(!reaches(&paths, &root.join("src/copies/one")), "{paths:?}");
}

#[test]
fn the_walk_in_a_worktree_hides_the_worktrees_inside_it() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    let common = repository(&root.join("main"), WORKING_TREE);
    let wt = root.join("wt");
    add_worktree(&common, &wt, "wt");
    add_worktree(&common, &wt.join("inner"), "inner");
    std::fs::create_dir_all(wt.join("src")).unwrap();
    std::fs::write(wt.join("src/lib.rs"), "fn lib() {}\n").unwrap();

    // The root is walked, whatever it is, and so is a path below it.
    let paths = walked(&wt, &WalkOptions::default());
    assert!(paths.contains(&wt.join("marker.rs")));
    assert!(paths.contains(&wt.join("src/lib.rs")));
    assert!(!reaches(&paths, &wt.join("inner")), "{paths:?}");
    let below = walked(&wt.join("src"), &WalkOptions::default());
    assert!(below.contains(&wt.join("src/lib.rs")));
}

#[test]
fn the_walk_walks_a_worktree_of_another_repository() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path().join("code");
    let other = repository(&workspace.path().join("app"), WORKING_TREE);
    repository(&root, WORKING_TREE);
    add_worktree(&other, &root.join("hotfix"), "hotfix");

    let paths = walked(&root, &WalkOptions::default());
    assert!(paths.contains(&root.join("hotfix/marker.rs")), "{paths:?}");
}

#[test]
fn the_walk_walks_the_checkouts_of_a_bare_repository() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    let common = repository(root, BARE);
    add_worktree(&common, &root.join("main"), "main");
    add_worktree(&common, &root.join("feat"), "feat");

    let paths = walked(root, &WalkOptions::default());
    assert!(paths.contains(&root.join("main/marker.rs")), "{paths:?}");
    assert!(paths.contains(&root.join("feat/marker.rs")), "{paths:?}");

    // The same folder layout with a working tree would hide them.
    std::fs::write(common.join("config"), WORKING_TREE).unwrap();
    let paths = walked(root, &WalkOptions::default());
    assert!(!reaches(&paths, &root.join("main")), "{paths:?}");
    assert!(!reaches(&paths, &root.join("feat")), "{paths:?}");
}

#[test]
fn the_walk_outside_any_repository_hides_nothing() {
    let elsewhere = tempfile::tempdir().unwrap();
    let common = repository(elsewhere.path(), WORKING_TREE);
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    add_worktree(&common, &root.join("copies/one"), "one");

    let paths = walked(root, &WalkOptions::default());
    assert!(
        paths.contains(&root.join("copies/one/marker.rs")),
        "{paths:?}"
    );
}

#[test]
fn the_walk_walks_a_stale_worktree_pointer() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    let common = repository(root, WORKING_TREE);
    std::fs::create_dir_all(root.join("gone")).unwrap();
    std::fs::write(
        root.join("gone/.git"),
        format!("gitdir: {}\n", common.join("worktrees/gone").display()),
    )
    .unwrap();
    std::fs::write(root.join("gone/marker.rs"), "fn marker() {}\n").unwrap();

    let paths = walked(root, &WalkOptions::default());
    assert!(paths.contains(&root.join("gone/marker.rs")), "{paths:?}");
}

#[test]
fn the_walk_walks_submodules_and_plain_nested_repositories() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    let common = repository(root, WORKING_TREE);
    // A submodule added at `worktrees/foo` keeps its git folder under
    // `.git/modules/worktrees/foo`: a folder named `worktrees`, but not
    // `<common>/worktrees/<name>`.
    let module = common.join("modules/worktrees/foo");
    std::fs::create_dir_all(&module).unwrap();
    std::fs::create_dir_all(root.join("worktrees/foo")).unwrap();
    std::fs::write(
        root.join("worktrees/foo/.git"),
        format!("gitdir: {}\n", module.display()),
    )
    .unwrap();
    std::fs::write(root.join("worktrees/foo/lib.rs"), "fn lib() {}\n").unwrap();
    // A submodule at an ordinary path, pointing relative.
    std::fs::create_dir_all(common.join("modules/sub")).unwrap();
    std::fs::create_dir_all(root.join("sub")).unwrap();
    std::fs::write(root.join("sub/.git"), "gitdir: ../.git/modules/sub\n").unwrap();
    std::fs::write(root.join("sub/lib.rs"), "fn lib() {}\n").unwrap();
    // A plain repository nested in the workspace.
    std::fs::create_dir_all(root.join("nested/.git")).unwrap();
    std::fs::write(root.join("nested/lib.rs"), "fn lib() {}\n").unwrap();

    let paths = walked(root, &WalkOptions::default());
    assert!(
        paths.contains(&root.join("worktrees/foo/lib.rs")),
        "{paths:?}"
    );
    assert!(paths.contains(&root.join("sub/lib.rs")));
    assert!(paths.contains(&root.join("nested/lib.rs")));
}

#[cfg(unix)]
#[test]
fn the_walk_does_not_follow_a_symlinked_git_file() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    let common = repository(root, WORKING_TREE);
    add_worktree(&common, &root.join("real"), "real");
    std::fs::create_dir_all(root.join("linked")).unwrap();
    symlink(root.join("real/.git"), root.join("linked/.git")).unwrap();
    std::fs::write(root.join("linked/marker.rs"), "fn marker() {}\n").unwrap();

    let paths = walked(root, &WalkOptions::default());
    assert!(paths.contains(&root.join("linked/marker.rs")), "{paths:?}");
    assert!(!reaches(&paths, &root.join("real")));
}

#[test]
fn the_walk_enters_a_worktree_when_asked() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    let common = repository(root, WORKING_TREE);
    add_worktree(&common, &root.join("copies/one"), "one");

    let paths = walked(
        root,
        &WalkOptions {
            enter_worktrees: true,
            ..WalkOptions::default()
        },
    );
    assert!(paths.contains(&root.join("copies/one")));
    assert!(paths.contains(&root.join("copies/one/marker.rs")));
}

#[test]
fn the_walk_skips_names_and_worktrees_together() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    let common = repository(root, WORKING_TREE);
    std::fs::create_dir_all(root.join("target")).unwrap();
    std::fs::write(root.join("target/out.rs"), "x\n").unwrap();
    std::fs::write(root.join("main.rs"), "fn main() {}\n").unwrap();
    add_worktree(&common, &root.join("copies/one"), "one");

    let options = WalkOptions {
        skip_names: vec!["target".into()],
        ..WalkOptions::default()
    };
    let paths = walked(root, &options);
    assert!(paths.contains(&root.join("main.rs")));
    assert!(!reaches(&paths, &root.join("target")));
    assert!(!reaches(&paths, &root.join("copies/one")));

    let paths = walked(
        root,
        &WalkOptions {
            enter_worktrees: true,
            ..options
        },
    );
    assert!(paths.contains(&root.join("copies/one/marker.rs")));
    assert!(!reaches(&paths, &root.join("target")));
}

/// `git clone --bare url proj/.bare`, `proj/.git` holding `gitdir: ./.bare`,
/// `git worktree add main` and `feat`: `.git` is a file, and the bare
/// repository it names has no `commondir`.
#[test]
fn the_walk_walks_the_checkouts_of_a_dot_bare_repository() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    let common = repository(root, BARE);
    std::fs::rename(&common, root.join(".bare")).unwrap();
    let common = root.join(".bare").canonicalize().unwrap();
    std::fs::write(root.join(".git"), "gitdir: ./.bare\n").unwrap();
    add_worktree(&common, &root.join("main"), "main");
    add_worktree(&common, &root.join("feat"), "feat");

    let paths = walked(root, &WalkOptions::default());
    assert!(paths.contains(&root.join("main/marker.rs")), "{paths:?}");
    assert!(paths.contains(&root.join("feat/marker.rs")), "{paths:?}");

    // With a working tree in `.bare` they would be copies.
    std::fs::write(common.join("config"), WORKING_TREE).unwrap();
    let paths = walked(root, &WalkOptions::default());
    assert!(!reaches(&paths, &root.join("main")), "{paths:?}");
}

/// `git sparse-checkout` in a worktree sets `extensions.worktreeConfig` and
/// moves `core.bare` from `config` to `config.worktree`.
#[test]
fn the_walk_reads_bare_from_the_worktree_config() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    let common = repository(root, "[core]\n[extensions]\n\tworktreeConfig = true\n");
    std::fs::write(common.join("config.worktree"), BARE).unwrap();
    add_worktree(&common, &root.join("main"), "main");
    add_worktree(&common, &root.join("feat"), "feat");

    let paths = walked(root, &WalkOptions::default());
    assert!(paths.contains(&root.join("main/marker.rs")), "{paths:?}");
    assert!(paths.contains(&root.join("feat/marker.rs")), "{paths:?}");

    // Without the extension `config.worktree` is not read.
    std::fs::write(common.join("config"), "[core]\n").unwrap();
    let paths = walked(root, &WalkOptions::default());
    assert!(!reaches(&paths, &root.join("main")), "{paths:?}");
}

#[test]
fn the_walk_hides_only_what_the_back_link_confirms() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    let common = repository(root, WORKING_TREE);
    add_worktree(&common, &root.join("copies/one"), "one");

    // A forged pointer at another worktree's real admin folder.
    std::fs::create_dir_all(root.join("copies/forged")).unwrap();
    std::fs::write(
        root.join("copies/forged/.git"),
        format!("gitdir: {}\n", common.join("worktrees/one").display()),
    )
    .unwrap();
    std::fs::write(root.join("copies/forged/marker.rs"), "x\n").unwrap();

    // A copied worktree: the same `.git` file, the admin folder names another.
    std::fs::create_dir_all(root.join("copies/copy")).unwrap();
    std::fs::copy(root.join("copies/one/.git"), root.join("copies/copy/.git")).unwrap();
    std::fs::write(root.join("copies/copy/marker.rs"), "x\n").unwrap();

    // A relative pointer with a relative back-link (`worktree.useRelativePaths`).
    add_worktree(&common, &root.join("copies/rel"), "rel");
    std::fs::write(
        root.join("copies/rel/.git"),
        "gitdir: ../../.git/worktrees/rel\n",
    )
    .unwrap();
    std::fs::write(
        common.join("worktrees/rel/gitdir"),
        "../../../copies/rel/.git\n",
    )
    .unwrap();

    // A worktree moved by hand: its admin folder still names the old place.
    add_worktree(&common, &root.join("copies/old"), "moved");
    std::fs::rename(root.join("copies/old"), root.join("copies/new")).unwrap();

    let paths = walked(root, &WalkOptions::default());
    assert!(!reaches(&paths, &root.join("copies/one")), "{paths:?}");
    assert!(!reaches(&paths, &root.join("copies/rel")), "{paths:?}");
    assert!(
        paths.contains(&root.join("copies/forged/marker.rs")),
        "{paths:?}"
    );
    assert!(
        paths.contains(&root.join("copies/copy/marker.rs")),
        "{paths:?}"
    );
    assert!(
        paths.contains(&root.join("copies/new/marker.rs")),
        "{paths:?}"
    );
}

/// A pointer outside `<common>/worktrees/` is not the repository's, and is not
/// looked at: the walk does not resolve it.
#[test]
fn the_walk_does_not_resolve_a_pointer_outside_the_worktrees_folder() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    let common = repository(root, WORKING_TREE);
    let deeper = format!("gitdir: {}/worktrees/one/deeper\n", common.display());
    for (name, pointer) in [
        ("absolute", "gitdir: /no/such/lulu-place/worktrees/one\n"),
        ("sideways", deeper.as_str()),
        ("escaping", "gitdir: ../../../../../no/such/worktrees/one\n"),
    ] {
        std::fs::create_dir_all(root.join("copies").join(name)).unwrap();
        std::fs::write(root.join("copies").join(name).join(".git"), pointer).unwrap();
        std::fs::write(root.join("copies").join(name).join("marker.rs"), "x\n").unwrap();
    }

    let paths = walked(root, &WalkOptions::default());
    for name in ["absolute", "sideways", "escaping"] {
        assert!(
            paths.contains(&root.join("copies").join(name).join("marker.rs")),
            "{name}: {paths:?}"
        );
    }
}

/// A real worktree (admin folder, `commondir`, a matching back-link) whose
/// pointer is spelled through a link is not read as one: the spelling is
/// refused before anything is resolved, though everything else would match.
#[cfg(unix)]
#[test]
fn the_walk_walks_a_worktree_whose_pointer_is_spelled_through_a_link() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    let common = repository(root, WORKING_TREE);
    add_worktree(&common, &root.join("copies/one"), "one");
    symlink(common.join("worktrees"), root.join("link")).unwrap();
    std::fs::write(
        root.join("copies/one/.git"),
        format!(
            "gitdir: {}\n",
            root.canonicalize().unwrap().join("link/one").display()
        ),
    )
    .unwrap();

    let paths = walked(root, &WalkOptions::default());
    assert!(
        paths.contains(&root.join("copies/one/marker.rs")),
        "{paths:?}"
    );
}

/// A pointer that reads as `<common>/worktrees/alias` but resolves, through a
/// link, to an admin-shaped folder elsewhere (whose back-link names this
/// folder) is not the repository's either.
#[cfg(unix)]
#[test]
fn the_walk_walks_a_worktree_whose_admin_folder_resolves_elsewhere() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    let common = repository(root, WORKING_TREE);
    let copy = root.join("copies/alias");
    let outside = root.join("elsewhere/admin");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::create_dir_all(&copy).unwrap();
    std::fs::write(outside.join("commondir"), "../../.git\n").unwrap();
    std::fs::write(
        outside.join("gitdir"),
        format!("{}\n", copy.join(".git").display()),
    )
    .unwrap();
    symlink(&outside, common.join("worktrees/alias")).unwrap();
    std::fs::write(
        copy.join(".git"),
        format!("gitdir: {}\n", common.join("worktrees/alias").display()),
    )
    .unwrap();
    std::fs::write(copy.join("marker.rs"), "x\n").unwrap();

    let paths = walked(root, &WalkOptions::default());
    assert!(paths.contains(&copy.join("marker.rs")), "{paths:?}");
}

fn config_of(text: &str) -> GitCoreConfig {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("config"), text).unwrap();
    git_core_config(dir.path())
}

#[test]
fn the_core_config_says_bare_and_worktree_as_git_reads_them() {
    let bare = GitCoreConfig {
        bare: true,
        worktree: false,
    };
    let none = GitCoreConfig::default();
    for text in [
        "[core]\n\tbare = true\n",
        "[CORE]\nBARE=Yes\n",
        "[core]\nbare = ON\n",
        "[core]\nbare = 1\n",
        "[core]\n\tbare\n",
        "[core] bare = true\n",
        "[core]\nbare = true ; a comment\n",
        "[core]\nbare = \"true\"\n",
        "[remote \"o\"]\nbare = false\n[core]\nbare = true\n",
        "[core]\nbare = false\nbare = true\n",
    ] {
        assert_eq!(config_of(text), bare, "{text:?}");
    }
    for text in [
        "",
        "[core]\n\trepositoryformatversion = 0\n",
        "[core]\nbare = false\n",
        "[core]\nbare = 0\n",
        "[core]\nbare = off\n",
        "[core]\nbare = true\nbare = false\n",
        "[core \"x\"]\nbare = true\n",
        "[remote \"o\"]\nbare = true\n",
        "[core]\n# bare = true\n; bare = true\n",
        "[core]\nbare = false # true\n",
        "bare = true\n[core]\n",
        "[core\nbare = true\n",
    ] {
        assert_eq!(config_of(text), none, "{text:?}");
    }
    assert_eq!(
        config_of("[core]\n\tworktree = ../elsewhere\n"),
        GitCoreConfig {
            bare: false,
            worktree: true
        }
    );
    assert!(!config_of("[other]\nworktree = x\n").worktree);
    assert!(!config_of("[core]\n# worktree = x\n").worktree);

    // No config, a folder where the file should be, and a link are unknown.
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(git_core_config(dir.path()), none);
    std::fs::create_dir(dir.path().join("config")).unwrap();
    assert_eq!(git_core_config(dir.path()), none);
    #[cfg(unix)]
    {
        let real = dir.path().join("real");
        std::fs::write(&real, BARE).unwrap();
        let linked = tempfile::tempdir().unwrap();
        symlink(&real, linked.path().join("config")).unwrap();
        assert_eq!(git_core_config(linked.path()), none);
    }
}

/// The values git moves to `config.worktree` once `extensions.worktreeConfig`
/// is on win over the shared `config`; without the extension that file is not
/// read. A leading byte order mark does not hide the first section.
#[test]
fn the_core_config_reads_the_worktree_config_and_skips_a_bom() {
    let of = |config: &str, own: Option<&str>| {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("config"), config).unwrap();
        if let Some(own) = own {
            std::fs::write(dir.path().join("config.worktree"), own).unwrap();
        }
        git_core_config(dir.path())
    };
    let on = "[core]\n[extensions]\n\tworktreeConfig = true\n";
    let bare = GitCoreConfig {
        bare: true,
        worktree: false,
    };
    assert_eq!(of(on, Some(BARE)), bare);
    assert_eq!(
        of("[core]\n[Extensions]\nWORKTREECONFIG\n", Some(BARE)),
        bare
    );
    assert_eq!(of("[extensions]\nworktreeConfig = yes\n", Some(BARE)), bare);
    // Its values win over the shared file's.
    assert_eq!(
        of(
            "[core]\n\tbare = true\n[extensions]\n\tworktreeConfig = true\n",
            Some("[core]\n\tbare = false\n")
        ),
        GitCoreConfig::default()
    );
    assert_eq!(
        of(on, Some("[core]\n\tworktree = /elsewhere\n")),
        GitCoreConfig {
            bare: false,
            worktree: true
        }
    );
    // Off, absent, or not in `[extensions]`: `config.worktree` is not read.
    assert_eq!(of("[core]\n", Some(BARE)), GitCoreConfig::default());
    assert_eq!(
        of(
            "[core]\n[extensions]\n\tworktreeConfig = false\n",
            Some(BARE)
        ),
        GitCoreConfig::default()
    );
    assert_eq!(
        of("[core]\n\tworktreeConfig = true\n", Some(BARE)),
        GitCoreConfig::default()
    );
    assert_eq!(of(on, None), GitCoreConfig::default());

    assert_eq!(of("\u{feff}[core]\n\tbare = true\n", None), bare);
    assert_eq!(of(&format!("\u{feff}{on}"), Some(BARE)), bare);
}

#[test]
fn lulu_gitignore_is_written_on_fresh_workspace_state_dir() {
    let workspace = tempfile::tempdir().unwrap();

    ensure_dir_nofollow(workspace.path(), Path::new(".lulu/sessions/s1"), "test").unwrap();

    assert_eq!(
        std::fs::read_to_string(workspace.path().join(".lulu/.gitignore")).unwrap(),
        "*\n"
    );
}

#[test]
fn lulu_gitignore_existing_file_is_not_overwritten() {
    let workspace = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(workspace.path().join(".lulu")).unwrap();
    std::fs::write(workspace.path().join(".lulu/.gitignore"), "keep\n").unwrap();

    ensure_dir_nofollow(workspace.path(), Path::new(".lulu/sessions/s1"), "test").unwrap();

    assert_eq!(
        std::fs::read_to_string(workspace.path().join(".lulu/.gitignore")).unwrap(),
        "keep\n"
    );
}

#[cfg(unix)]
#[test]
fn locked_jsonl_prune_stages_and_renames_without_losing_content() {
    use std::os::unix::fs::MetadataExt as _;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    let original = (0..80)
        .map(|i| format!("old-{i}"))
        .collect::<Vec<_>>()
        .join("\n");
    std::fs::write(&path, format!("{original}\n")).unwrap();
    let before_ino = std::fs::metadata(&path).unwrap().ino();

    let options = LockedJsonlOptions {
        lock_file_name: "events.lock",
        max_bytes: 32,
        tail_read_bytes: 512,
        keep_lines: 5,
        lock_timeout: Duration::from_millis(50),
        retry_interval: Duration::from_millis(5),
    };
    assert_eq!(
        append_jsonl_locked(&path, "new-line", &options).unwrap(),
        LockedJsonlOutcome::Appended
    );

    let after_ino = std::fs::metadata(&path).unwrap().ino();
    let contents = std::fs::read_to_string(&path).unwrap();
    assert_ne!(before_ino, after_ino, "prune should publish by rename");
    assert!(contents.contains("old-79"));
    assert!(contents.contains("new-line"));
    assert!(!contents.contains("old-0"));
    assert_eq!(
        std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().contains(".tmp"))
            .count(),
        0
    );
}

#[test]
fn locked_jsonl_append_times_out_on_held_lock() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("manifest.jsonl");
    let lock_path = dir.path().join("manifest.lock");
    let lock = open_nofollow(&lock_path, true, true, true, false).unwrap();
    lock.lock().unwrap();

    let options = LockedJsonlOptions {
        lock_file_name: "manifest.lock",
        max_bytes: 1024,
        tail_read_bytes: 1024,
        keep_lines: 10,
        lock_timeout: Duration::from_millis(20),
        retry_interval: Duration::from_millis(5),
    };
    let started = Instant::now();
    let outcome = append_jsonl_locked(&path, "blocked", &options).unwrap();
    assert_eq!(outcome, LockedJsonlOutcome::LockTimeout);
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "lock timeout test must stay bounded"
    );
    assert!(!path.exists());
}

#[cfg(unix)]
fn mode_of(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[cfg(unix)]
#[test]
fn lulu_dirs_are_created_owner_only_and_tightened_when_they_exist() {
    use std::os::unix::fs::PermissionsExt as _;

    let workspace = tempfile::tempdir().unwrap();
    ensure_dir_nofollow(workspace.path(), Path::new(".lulu/sessions/s1"), "test").unwrap();
    for relative in [".lulu", ".lulu/sessions", ".lulu/sessions/s1"] {
        assert_eq!(
            mode_of(&workspace.path().join(relative)),
            0o700,
            "{relative} must be owner-only"
        );
    }

    // A store an older build left world-readable is tightened on reuse.
    let sessions = workspace.path().join(".lulu/sessions");
    std::fs::set_permissions(&sessions, std::fs::Permissions::from_mode(0o755)).unwrap();
    ensure_dir_nofollow(workspace.path(), Path::new(".lulu/sessions/s2"), "test").unwrap();
    assert_eq!(mode_of(&sessions), 0o700);

    // The user's own tree keeps the umask default, whatever it is here.
    ensure_dir_nofollow(workspace.path(), Path::new("src/generated"), "test").unwrap();
    std::fs::create_dir(workspace.path().join("plain")).unwrap();
    assert_eq!(
        mode_of(&workspace.path().join("src/generated")),
        mode_of(&workspace.path().join("plain"))
    );
}

#[cfg(unix)]
#[test]
fn spill_files_are_owner_only_but_source_files_keep_umask_default() {
    let workspace = tempfile::tempdir().unwrap();
    let cache = ensure_dir_nofollow(workspace.path(), Path::new(".lulu/cache"), "test").unwrap();
    let spill = cache.join("call-1.txt");
    write_file_nofollow(&spill, b"tool output", "test").unwrap();
    assert_eq!(mode_of(&spill), 0o600);

    write_workspace_file_atomic_nofollow(
        workspace.path(),
        Path::new(".lulu/state.json"),
        b"{}",
        "test",
    )
    .unwrap();
    assert_eq!(mode_of(&workspace.path().join(".lulu/state.json")), 0o600);

    write_workspace_file_atomic_nofollow(workspace.path(), Path::new("notes.txt"), b"hi", "test")
        .unwrap();
    std::fs::write(workspace.path().join("plain.txt"), "hi").unwrap();
    assert_eq!(
        mode_of(&workspace.path().join("notes.txt")),
        mode_of(&workspace.path().join("plain.txt")),
        "source-tree writes must not be narrowed to owner-only"
    );
}

#[cfg(unix)]
#[test]
fn locked_jsonl_files_and_lock_are_owner_only_including_after_prune() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("events.jsonl");
    let lock_path = dir.path().join("events.lock");
    let options = LockedJsonlOptions {
        lock_file_name: "events.lock",
        max_bytes: 32,
        tail_read_bytes: 1024,
        keep_lines: 1,
        lock_timeout: Duration::from_millis(200),
        retry_interval: Duration::from_millis(5),
    };

    append_jsonl_locked(&path, r#"{"n":1}"#, &options).unwrap();
    assert_eq!(mode_of(&path), 0o600, "fresh journal must be owner-only");
    assert_eq!(mode_of(&lock_path), 0o600, "lock file must be owner-only");

    // Push the file past `max_bytes` so the next append prunes by staging a
    // replacement and renaming it over the journal.
    for n in 2..8 {
        append_jsonl_locked(&path, &format!(r#"{{"n":{n}}}"#), &options).unwrap();
    }
    assert_eq!(mode_of(&path), 0o600, "pruned journal must stay owner-only");
}

/// `tool_path` places a path as the io tools touch it and the gate judges it:
/// `~` is the home folder, a relative path starts at the first root, and `.`
/// and `..` are folded. Another user's `~` is a name.
#[test]
fn tool_path_places_a_path_as_the_tools_do() {
    let (primary, home) = (Path::new("/work/app"), Path::new("/home/me"));
    let place = |spelled: &str| tool_path(primary, Some(home), Path::new(spelled));
    assert_eq!(place("src/main.rs"), Path::new("/work/app/src/main.rs"));
    assert_eq!(place("../lib/x.rs"), Path::new("/work/lib/x.rs"));
    assert_eq!(place("/tmp/./a/../b.json"), Path::new("/tmp/b.json"));
    assert_eq!(place("~"), home);
    assert_eq!(place("~/notes.md"), Path::new("/home/me/notes.md"));
    assert_eq!(place("~them/x"), Path::new("/work/app/~them/x"));
    assert_eq!(
        tool_path(primary, None, Path::new("~/x")),
        Path::new("/work/app/~/x"),
        "with no home, `~` is a name"
    );
}

/// `ToolSpelling` writes a place as the file tools take it: relative to the
/// primary root under it, `.` for the root, absolute elsewhere, and a first
/// component of `~` is not left to be read as the home folder.
#[test]
fn a_result_names_a_place_as_the_file_tools_take_it() {
    let spelling = ToolSpelling::new(Path::new("/work/app"));
    assert_eq!(spelling.of(Path::new("/work/app/src/a.rs")), "src/a.rs");
    assert_eq!(spelling.of(Path::new("/work/app/./src/../b.rs")), "b.rs");
    assert_eq!(spelling.of(Path::new("/work/app")), ".");
    assert_eq!(spelling.of(Path::new("/work/app/~/x.rs")), "./~/x.rs");
    assert_eq!(spelling.of(Path::new("/work/app/~x/y.rs")), "~x/y.rs");
    assert_eq!(
        spelling.of(Path::new("/work/other/a.rs")),
        "/work/other/a.rs"
    );
    assert_eq!(
        spelling.of(Path::new("/work/application/a.rs")),
        "/work/application/a.rs"
    );
    assert_eq!(spelling.of(Path::new("/work")), "/work");
    // What it writes is what `tool_path` places, back at the same file.
    let home = Path::new("/home/me");
    for place in ["/work/app/src/a.rs", "/work/app/~/x.rs", "/work/app"] {
        let written = spelling.of(Path::new(place));
        assert_eq!(
            tool_path(Path::new("/work/app"), Some(home), Path::new(&written)),
            Path::new(place),
            "{written}"
        );
    }
}

/// A root has two spellings where a link leads to it (`/var` on macOS): a
/// place is relative to it whichever spelling the root or the place carries.
#[cfg(unix)]
#[test]
fn a_place_is_relative_to_the_root_in_either_spelling() {
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().canonicalize().unwrap();
    let alias = dir.path().join("alias");
    symlink(&real, &alias).unwrap();
    std::fs::create_dir(real.join("sub")).unwrap();
    // The root as the link spells it; a place as the disk names it.
    let by_link = ToolSpelling::new(&alias);
    assert_eq!(by_link.of(&real.join("sub/a.rs")), "sub/a.rs");
    assert_eq!(by_link.of(&alias.join("sub/a.rs")), "sub/a.rs");
    // The root as the disk names it.
    let by_disk = ToolSpelling::new(&real);
    assert_eq!(by_disk.of(&real.join("sub/a.rs")), "sub/a.rs");
    assert_eq!(by_disk.of(&real), ".");
}

/// The anywhere resolvers place a path outside every root where the disk
/// puts it, with its folder as the root, and still refuse a symlink as the
/// last part; the workspace resolvers still refuse it.
#[cfg(unix)]
#[test]
fn the_anywhere_resolvers_reach_outside_and_refuse_a_last_link() {
    let workspace = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let real = outside.path().canonicalize().unwrap();
    std::fs::write(outside.path().join("notes.txt"), "beside").unwrap();
    let roots = [workspace.path().to_path_buf()];
    let notes = outside.path().join("notes.txt");

    let found = resolve_existing_anywhere(&roots, Some(&notes)).unwrap();
    assert_eq!(found.path, real.join("notes.txt"));
    assert_eq!(found.root, real);
    assert!(resolve_existing(&roots, Some(&notes)).is_err());

    // A file to make two folders below an existing one: the existing one is
    // the root, the rest is created below it.
    let deep = outside.path().join("a/b/new.json");
    let placed = resolve_candidate_anywhere(&roots, &deep).unwrap();
    assert_eq!(placed.root, real);
    assert_eq!(placed.path, real.join("a/b/new.json"));
    assert!(resolve_workspace_candidate(&roots, &deep).is_err());
    // An existing file's root is its folder.
    let existing = resolve_candidate_anywhere(&roots, &notes).unwrap();
    assert_eq!(
        (existing.root, existing.path),
        (real.clone(), real.join("notes.txt"))
    );

    // Through a linked folder in the workspace: where the link leads.
    symlink(outside.path(), workspace.path().join("linked")).unwrap();
    let through = resolve_candidate_anywhere(&roots, Path::new("linked/x.txt")).unwrap();
    assert_eq!(through.path, real.join("x.txt"));
    assert!(resolve_workspace_candidate(&roots, Path::new("linked/x.txt")).is_err());

    // A link as the last part is refused, read or write, inside or out.
    symlink(&notes, workspace.path().join("link.txt")).unwrap();
    symlink(&notes, outside.path().join("link.txt")).unwrap();
    for link in [
        workspace.path().join("link.txt"),
        outside.path().join("link.txt"),
    ] {
        assert!(
            resolve_existing_anywhere(&roots, Some(&link)).is_err(),
            "{link:?}"
        );
        assert!(
            resolve_candidate_anywhere(&roots, &link).is_err(),
            "{link:?}"
        );
    }

    // Inside the workspace they resolve as the workspace resolvers do.
    std::fs::write(workspace.path().join("main.rs"), "").unwrap();
    assert_eq!(
        resolve_existing_anywhere(&roots, Some(Path::new("main.rs"))).unwrap(),
        resolve_existing(&roots, Some(Path::new("main.rs"))).unwrap()
    );
    assert_eq!(
        resolve_candidate_anywhere(&roots, Path::new("src/new.rs")).unwrap(),
        resolve_workspace_candidate(&roots, Path::new("src/new.rs")).unwrap()
    );
}

/// A file at `dir/<relative>` holding `text`, its folders made.
fn put(dir: &Path, relative: &str, text: &str) {
    let path = dir.join(relative);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// The folder lulu keeps its worktrees in, as `ensure_lulu_gitignore` writes
/// it: `<repo>/.lulu/.gitignore` holds `*`.
fn lulu_worktrees(repo: &Path) -> PathBuf {
    put(repo, ".lulu/.gitignore", "*\n");
    repo.join(".lulu/worktrees/x")
}

#[test]
fn the_walk_in_a_worktree_is_not_filtered_by_the_lulu_folder_above_it() {
    let workspace = tempfile::tempdir().unwrap();
    let repo = workspace.path().join("repo");
    let common = repository(&repo, WORKING_TREE);
    let wt = lulu_worktrees(&repo);
    add_worktree(&common, &wt, "x");
    put(&wt, "src/lib.rs", "fn lib() {}\n");
    put(&wt, ".gitignore", "*.log\n");
    put(&wt, "src/debug.log", "x\n");

    // A walk of the worktree, one below it, and a one-level listing.
    let paths = walked(&wt, &WalkOptions::default());
    assert!(paths.contains(&wt.join("marker.rs")), "{paths:?}");
    assert!(paths.contains(&wt.join("src/lib.rs")), "{paths:?}");
    // Its own `.gitignore` still filters.
    assert!(!paths.contains(&wt.join("src/debug.log")), "{paths:?}");
    let below = walked(&wt.join("src"), &WalkOptions::default());
    assert!(below.contains(&wt.join("src/lib.rs")), "{below:?}");
    assert!(!below.contains(&wt.join("src/debug.log")), "{below:?}");
    let listing = walked(
        &wt.join("src"),
        &WalkOptions {
            max_depth: Some(1),
            ..WalkOptions::default()
        },
    );
    assert!(listing.contains(&wt.join("src/lib.rs")), "{listing:?}");
}

#[test]
fn the_walk_under_a_lulu_folder_without_a_git_file_is_not_filtered_by_it() {
    // Neither the worktree nor anything above it is a repository.
    let workspace = tempfile::tempdir().unwrap();
    let wt = lulu_worktrees(workspace.path());
    put(&wt, "src/lib.rs", "fn lib() {}\n");
    put(&wt, ".gitignore", "*.log\n");
    put(&wt, "src/debug.log", "x\n");

    let paths = walked(&wt, &WalkOptions::default());
    assert!(paths.contains(&wt.join("src/lib.rs")), "{paths:?}");
    assert!(!paths.contains(&wt.join("src/debug.log")), "{paths:?}");
}

#[test]
fn the_walk_of_a_folder_in_no_repository_ignores_the_parents_ignore_files() {
    let workspace = tempfile::tempdir().unwrap();
    // A dotfiles `~/.gitignore` and an `.ignore` of `*`.
    put(workspace.path(), ".gitignore", "*\n");
    put(workspace.path(), ".ignore", "*\n");
    let root = workspace.path().join("project");
    put(&root, "main.rs", "fn main() {}\n");
    put(&root, ".gitignore", "secret.rs\n");
    put(&root, "secret.rs", "x\n");

    let paths = walked(&root, &WalkOptions::default());
    assert!(paths.contains(&root.join("main.rs")), "{paths:?}");
    // The folder's own `.gitignore` still applies without a repository.
    assert!(!paths.contains(&root.join("secret.rs")), "{paths:?}");
}

#[test]
fn the_walk_of_a_repository_root_keeps_its_ignore_files_and_drops_the_ones_above() {
    let workspace = tempfile::tempdir().unwrap();
    put(workspace.path(), ".gitignore", "*\n");
    let root = workspace.path().join("repo");
    repository(&root, WORKING_TREE);
    put(&root, ".gitignore", "*.log\nbuild/\n");
    put(&root, "main.rs", "fn main() {}\n");
    put(&root, "top.log", "x\n");
    put(&root, "build/out.rs", "x\n");
    put(&root, "src/.gitignore", "gen.rs\n");
    put(&root, "src/lib.rs", "fn lib() {}\n");
    put(&root, "src/gen.rs", "x\n");
    put(&root, "src/deep/trace.log", "x\n");
    put(&root, ".git/info/exclude", "excluded.rs\n");
    put(&root, "excluded.rs", "x\n");

    let paths = walked(&root, &WalkOptions::default());
    assert!(paths.contains(&root.join("main.rs")), "{paths:?}");
    assert!(paths.contains(&root.join("src/lib.rs")), "{paths:?}");
    for hidden in [
        "top.log",
        "build/out.rs",
        "src/gen.rs",
        "src/deep/trace.log",
        "excluded.rs",
    ] {
        assert!(!paths.contains(&root.join(hidden)), "{hidden}: {paths:?}");
    }
}

#[test]
fn the_walk_of_a_subfolder_of_a_repository_honours_the_repository_up_to_its_top() {
    let workspace = tempfile::tempdir().unwrap();
    // Above the repository: not git's business, not the walk's.
    put(workspace.path(), ".gitignore", "*\n");
    let repo = workspace.path().join("repo");
    repository(&repo, WORKING_TREE);
    put(&repo, ".gitignore", "*.log\n/sub/build/\n");
    put(&repo, "sub/.gitignore", "gen.rs\n");
    put(&repo, "sub/main.rs", "fn main() {}\n");
    put(&repo, "sub/top.log", "x\n");
    put(&repo, "sub/gen.rs", "x\n");
    put(&repo, "sub/build/out.rs", "x\n");
    put(&repo, "sub/pkg/lib.rs", "fn lib() {}\n");
    put(&repo, "sub/pkg/deep.log", "x\n");
    put(&repo, "other.rs", "fn other() {}\n");

    let root = repo.join("sub");
    let paths = walked(&root, &WalkOptions::default());
    assert!(paths.contains(&root.join("main.rs")), "{paths:?}");
    assert!(paths.contains(&root.join("pkg/lib.rs")), "{paths:?}");
    for hidden in ["top.log", "gen.rs", "build/out.rs", "pkg/deep.log"] {
        assert!(!paths.contains(&root.join(hidden)), "{hidden}: {paths:?}");
    }
    // The walk stays in its root.
    assert!(!paths.contains(&repo.join("other.rs")), "{paths:?}");
    // A deeper root reads the same files.
    let deeper = walked(&root.join("pkg"), &WalkOptions::default());
    assert!(deeper.contains(&root.join("pkg/lib.rs")), "{deeper:?}");
    assert!(!deeper.contains(&root.join("pkg/deep.log")), "{deeper:?}");
}

#[test]
fn the_walk_in_a_subfolder_of_a_worktree_stops_at_the_worktrees_top() {
    let workspace = tempfile::tempdir().unwrap();
    let repo = workspace.path().join("repo");
    let common = repository(&repo, WORKING_TREE);
    let wt = lulu_worktrees(&repo);
    add_worktree(&common, &wt, "x");
    put(&wt, ".gitignore", "*.log\n");
    put(&wt, "src/lib.rs", "fn lib() {}\n");
    put(&wt, "src/debug.log", "x\n");

    let paths = walked(&wt.join("src"), &WalkOptions::default());
    assert!(paths.contains(&wt.join("src/lib.rs")), "{paths:?}");
    // The worktree's own `.gitignore` is below its top and still counts.
    assert!(!paths.contains(&wt.join("src/debug.log")), "{paths:?}");
}

/// A `.git` that links nowhere is no repository to git or to the `ignore`
/// crate, so the walk must not take it for a top: the crate would then apply
/// no ignore file at all.
#[cfg(unix)]
#[test]
fn a_dangling_git_link_above_the_root_is_no_top() {
    let workspace = tempfile::tempdir().unwrap();
    let repo = workspace.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    symlink(workspace.path().join("missing"), repo.join(".git")).unwrap();
    put(&repo, "sub/.gitignore", "*.log\n");
    put(&repo, "sub/a.rs", "fn a() {}\n");
    put(&repo, "sub/a.log", "x\n");

    let root = repo.join("sub");
    let paths = walked(&root, &WalkOptions::default());
    assert!(paths.contains(&root.join("a.rs")), "{paths:?}");
    assert!(!paths.contains(&root.join("a.log")), "{paths:?}");
}

/// A Jujutsu repository is a top too, as the `ignore` crate counts it.
#[test]
fn a_jujutsu_folder_above_the_root_is_a_top() {
    let workspace = tempfile::tempdir().unwrap();
    put(workspace.path(), ".gitignore", "*\n");
    let repo = workspace.path().join("repo");
    std::fs::create_dir_all(repo.join(".jj")).unwrap();
    put(&repo, ".gitignore", "*.log\n");
    put(&repo, "sub/a.rs", "fn a() {}\n");
    put(&repo, "sub/a.log", "x\n");

    let root = repo.join("sub");
    let paths = walked(&root, &WalkOptions::default());
    assert!(paths.contains(&root.join("a.rs")), "{paths:?}");
    assert!(!paths.contains(&root.join("a.log")), "{paths:?}");
}

/// Sets an environment variable for a test and puts it back after.
struct EnvGuard(&'static str, Option<std::ffi::OsString>);

impl EnvGuard {
    fn set(name: &'static str, value: &Path) -> Self {
        let before = std::env::var_os(name);
        std::env::set_var(name, value);
        Self(name, before)
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        match self.1.take() {
            Some(value) => std::env::set_var(self.0, value),
            None => std::env::remove_var(self.0),
        }
    }
}

/// The user's global ignore file (`core.excludesFile`) is not a parent's
/// ignore file: it still applies at a repository's top, below it, in a
/// worktree and in a folder with no repository. The config is the test's own
/// (`GIT_CONFIG_GLOBAL`), never the real home's, and the pattern is one no
/// other test's file matches.
#[test]
fn the_global_ignore_file_still_applies_to_every_kind_of_root() {
    let workspace = tempfile::tempdir().unwrap();
    let excludes = workspace.path().join("global-ignore");
    std::fs::write(&excludes, "*.globalonly\n").unwrap();
    let config = workspace.path().join("global-config");
    std::fs::write(
        &config,
        format!("[core]\n\texcludesFile = {}\n", excludes.display()),
    )
    .unwrap();
    let _config = EnvGuard::set("GIT_CONFIG_GLOBAL", &config);

    let repo = workspace.path().join("repo");
    let common = repository(&repo, WORKING_TREE);
    let wt = lulu_worktrees(&repo);
    add_worktree(&common, &wt, "x");
    let plain = workspace.path().join("plain");
    for dir in [&repo, &wt, &plain] {
        put(dir, "sub/a.rs", "fn a() {}\n");
        put(dir, "sub/a.globalonly", "x\n");
        put(dir, "top.globalonly", "x\n");
    }

    let roots = [
        &repo,
        &repo.join("sub"),
        &wt,
        &wt.join("sub"),
        &plain,
        &plain.join("sub"),
    ];
    for root in roots {
        let paths = walked(root, &WalkOptions::default());
        assert!(paths.iter().any(|path| path.ends_with("a.rs")), "{paths:?}");
        assert!(
            paths
                .iter()
                .all(|path| !path.to_string_lossy().ends_with(".globalonly")),
            "{root:?}: {paths:?}"
        );
    }
}

fn canon(path: &Path) -> PathBuf {
    path.canonicalize().unwrap()
}

#[test]
fn nested_worktrees_names_what_the_walk_hides() {
    let workspace = tempfile::tempdir().unwrap();
    let root = canon(workspace.path());
    let common = repository(&root, WORKING_TREE);
    // Under a hidden folder, as a session's checkout is, and under a plain one.
    add_worktree(&common, &root.join(".claude/worktrees/a"), "a");
    add_worktree(&common, &root.join("copies/b"), "b");
    // A relative pointer and back-link, as `worktree.useRelativePaths` writes.
    add_worktree(&common, &root.join("copies/rel"), "rel");
    std::fs::write(
        root.join("copies/rel/.git"),
        "gitdir: ../../.git/worktrees/rel\n",
    )
    .unwrap();
    std::fs::write(
        common.join("worktrees/rel/gitdir"),
        "../../../copies/rel/.git\n",
    )
    .unwrap();

    let named = nested_worktrees(&root);
    assert_eq!(
        named,
        vec![
            root.join(".claude/worktrees/a"),
            root.join("copies/b"),
            root.join("copies/rel"),
        ]
    );
    // What the walk hides is what is named, whatever else it is told.
    let paths = walked(&root, &wide_open());
    for dir in &named {
        assert!(!reaches(&paths, dir), "{dir:?} in {paths:?}");
    }
}

#[test]
fn nested_worktrees_from_a_subfolder_and_from_a_worktree() {
    let workspace = tempfile::tempdir().unwrap();
    let root = canon(workspace.path());
    let common = repository(&root.join("main"), WORKING_TREE);
    let main = root.join("main");
    add_worktree(&common, &main.join("src/copies/one"), "one");
    add_worktree(&common, &root.join("wt"), "wt");
    add_worktree(&common, &root.join("wt/inner"), "inner");

    // A root below the top of the checkout names what is below the root only.
    assert_eq!(
        nested_worktrees(&main.join("src")),
        vec![main.join("src/copies/one")]
    );
    assert_eq!(nested_worktrees(&main.join("src/copies")).len(), 1);
    // A root inside a worktree is the opt-in: it is not named, and the ones
    // below it are.
    assert_eq!(
        nested_worktrees(&root.join("wt")),
        vec![root.join("wt/inner")]
    );
    assert!(nested_worktrees(&root.join("wt/inner")).is_empty());
    assert!(nested_worktrees(&main.join("src/copies/one")).is_empty());
}

#[test]
fn nested_worktrees_names_only_the_outermost() {
    let workspace = tempfile::tempdir().unwrap();
    let root = canon(workspace.path());
    let common = repository(&root, WORKING_TREE);
    add_worktree(&common, &root.join("outer"), "outer");
    add_worktree(&common, &root.join("outer/inner"), "inner");

    assert_eq!(nested_worktrees(&root), vec![root.join("outer")]);
}

#[test]
fn one_list_of_worktrees_answers_for_every_root_of_its_repository() {
    let workspace = tempfile::tempdir().unwrap();
    let root = canon(workspace.path());
    let common = repository(&root.join("main"), WORKING_TREE);
    let main = root.join("main");
    add_worktree(&common, &main.join("src/copies/one"), "one");
    add_worktree(&common, &main.join("tests/two"), "two");
    // A folder that is no worktree in the list is not named.
    std::fs::create_dir_all(main.join("docs/plain")).unwrap();

    let list = LinkedWorktrees::of(&main).expect("a repository with a list");
    assert!(list.serves(&main.join("src")));
    assert_eq!(list.below(&main).len(), 2);
    assert_eq!(
        list.below(&main.join("src")),
        nested_worktrees(&main.join("src"))
    );
    assert_eq!(
        list.below(&main.join("src")),
        vec![main.join("src/copies/one")]
    );
    assert!(list.below(&main.join("docs")).is_empty());
    // Another repository is not served, and a folder in none has no list.
    let other = root.join("other");
    repository(&other, WORKING_TREE);
    assert!(!list.serves(&other));
    let elsewhere = tempfile::tempdir().unwrap();
    assert!(!list.serves(elsewhere.path()));
    assert!(LinkedWorktrees::of(elsewhere.path()).is_none());
}

#[test]
fn nested_worktrees_names_nothing_for_another_repository_or_a_bare_one() {
    let workspace = tempfile::tempdir().unwrap();
    let root = canon(workspace.path());
    let other = repository(&root.join("app"), WORKING_TREE);
    repository(&root.join("code"), WORKING_TREE);
    add_worktree(&other, &root.join("code/hotfix"), "hotfix");
    assert!(nested_worktrees(&root.join("code")).is_empty());

    let bare = root.join("bare");
    std::fs::create_dir_all(&bare).unwrap();
    let common = repository(&bare, BARE);
    add_worktree(&common, &bare.join("main"), "main");
    assert!(nested_worktrees(&bare).is_empty());

    // No repository, and a folder that is not there.
    let elsewhere = tempfile::tempdir().unwrap();
    assert!(nested_worktrees(elsewhere.path()).is_empty());
    assert!(nested_worktrees(&root.join("missing")).is_empty());
}

#[test]
fn nested_worktrees_names_nothing_a_pointer_does_not_confirm() {
    let workspace = tempfile::tempdir().unwrap();
    let beside = canon(workspace.path()).join("beside");
    let root = canon(workspace.path()).join("code");
    std::fs::create_dir_all(&root).unwrap();
    let common = repository(&root, WORKING_TREE);
    add_worktree(&common, &root.join("copies/real"), "real");

    // A stale admin folder: its checkout is gone.
    std::fs::create_dir_all(common.join("worktrees/gone")).unwrap();
    std::fs::write(
        common.join("worktrees/gone/gitdir"),
        format!("{}\n", root.join("copies/gone/.git").display()),
    )
    .unwrap();
    // An admin folder whose checkout names another one back.
    add_worktree(&common, &root.join("copies/old"), "moved");
    std::fs::rename(root.join("copies/old"), root.join("copies/new")).unwrap();
    // A forged pointer at a real admin folder.
    std::fs::create_dir_all(root.join("copies/forged")).unwrap();
    std::fs::write(
        root.join("copies/forged/.git"),
        format!("gitdir: {}\n", common.join("worktrees/real").display()),
    )
    .unwrap();
    // A back-link outside the root, and one that is nonsense.
    add_worktree(&common, &beside, "beside");
    std::fs::create_dir_all(common.join("worktrees/junk")).unwrap();
    std::fs::write(common.join("worktrees/junk/gitdir"), "\n").unwrap();

    assert_eq!(nested_worktrees(&root), vec![root.join("copies/real")]);
}
