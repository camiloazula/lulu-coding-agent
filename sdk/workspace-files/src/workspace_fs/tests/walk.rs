//! The workspace walk: its bounds, ignore files, worktrees it hides, and where it stops.

use super::*;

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

#[test]
fn workspace_walker_omits_symlinked_files_and_directories() {
    let workspace = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("secret.txt"), "secret").unwrap();
    // A file link takes a privilege on Windows.
    #[cfg(unix)]
    symlink(
        outside.path().join("secret.txt"),
        workspace.path().join("file-link"),
    )
    .unwrap();
    link_folder(outside.path(), &workspace.path().join("dir-link"));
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
    assert!(!names.contains(&std::ffi::OsStr::new("secret.txt")));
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

// A file link takes a privilege on Windows.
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
    let common = dunce::canonicalize(root.join(".bare")).unwrap();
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
#[test]
fn the_walk_walks_a_worktree_whose_pointer_is_spelled_through_a_link() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    let common = repository(root, WORKING_TREE);
    add_worktree(&common, &root.join("copies/one"), "one");
    link_folder(&common.join("worktrees"), &root.join("link"));
    std::fs::write(
        root.join("copies/one/.git"),
        format!(
            "gitdir: {}\n",
            dunce::canonicalize(root)
                .unwrap()
                .join("link/one")
                .display()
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
    link_folder(&outside, &common.join("worktrees/alias"));
    std::fs::write(
        copy.join(".git"),
        format!("gitdir: {}\n", common.join("worktrees/alias").display()),
    )
    .unwrap();
    std::fs::write(copy.join("marker.rs"), "x\n").unwrap();

    let paths = walked(root, &WalkOptions::default());
    assert!(paths.contains(&copy.join("marker.rs")), "{paths:?}");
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
// A link to nothing, made as a file link: a privilege on Windows.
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
    // The long name, with `/`: a `~` in a Windows short name would be read as
    // the home folder, and git reads `\` as an escape.
    let excludes = dunce::canonicalize(&excludes).unwrap();
    std::fs::write(
        &config,
        format!("[core]\n\texcludesFile = {}\n", slash_spelled(&excludes)),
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
