use super::*;
use std::time::{Duration, Instant};

#[cfg(unix)]
use std::os::unix::fs::symlink;

#[test]
fn ensure_dir_rejects_symlinked_component() {
    let workspace = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    symlink(outside.path(), workspace.path().join(".lulu")).unwrap();

    let error =
        ensure_dir_nofollow(workspace.path(), Path::new(".lulu/sessions/s1"), "test").unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
}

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

/// A folder laid out as a linked worktree: a `.git` file whose `gitdir:` line
/// names `<repo>/.git/worktrees/one`, with a file `marker.rs` inside.
fn worktree_at(dir: &Path, pointer: &str) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join(".git"), pointer).unwrap();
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

#[test]
fn is_linked_worktree_reads_the_gitdir_pointer() {
    let dir = tempfile::tempdir().unwrap();
    let at = |name: &str| dir.path().join(name);

    worktree_at(&at("absolute"), "gitdir: /repo/.git/worktrees/one\n");
    assert!(is_linked_worktree(&at("absolute")));
    worktree_at(&at("relative"), "gitdir: ../.git/worktrees/one");
    assert!(is_linked_worktree(&at("relative")), "relative, no newline");
    worktree_at(
        &at("spaced"),
        "gitdir:   /repo/.git/worktrees/one  \r\nmore\n",
    );
    assert!(is_linked_worktree(&at("spaced")));

    worktree_at(&at("submodule"), "gitdir: ../.git/modules/sub\n");
    assert!(!is_linked_worktree(&at("submodule")));
    worktree_at(&at("direct"), "gitdir: /repo/.git/worktrees\n");
    assert!(
        !is_linked_worktree(&at("direct")),
        "no name below worktrees"
    );
    worktree_at(&at("garbage"), "not a pointer\n");
    assert!(!is_linked_worktree(&at("garbage")));
    worktree_at(&at("second"), "\ngitdir: /repo/.git/worktrees/one\n");
    assert!(!is_linked_worktree(&at("second")), "first line only");
    worktree_at(&at("empty"), "");
    assert!(!is_linked_worktree(&at("empty")));

    std::fs::create_dir_all(at("plain/.git")).unwrap();
    assert!(!is_linked_worktree(&at("plain")), "a .git folder");
    std::fs::create_dir_all(at("none")).unwrap();
    assert!(!is_linked_worktree(&at("none")));
    assert!(!is_linked_worktree(&at("missing")));

    #[cfg(unix)]
    {
        std::fs::create_dir_all(at("linked")).unwrap();
        symlink(at("absolute/.git"), at("linked/.git")).unwrap();
        assert!(!is_linked_worktree(&at("linked")), "a .git symlink");
    }
}

#[test]
fn workspace_walker_never_enters_a_nested_linked_worktree() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    std::fs::write(root.join("main.rs"), "fn main() {}\n").unwrap();
    worktree_at(
        &root.join("copies/one"),
        "gitdir: /repo/.git/worktrees/one\n",
    );

    let visible = walked(root, &WalkOptions::default());
    assert!(visible.contains(&root.join("main.rs")));
    assert!(visible.contains(&root.join("copies")));
    assert!(!visible
        .iter()
        .any(|path| path.starts_with(root.join("copies/one"))));

    let everything = WalkOptions {
        include_hidden: true,
        standard_filters: false,
        ..WalkOptions::default()
    };
    let all = walked(root, &everything);
    assert!(all.contains(&root.join("copies")));
    assert!(!all
        .iter()
        .any(|path| path.starts_with(root.join("copies/one"))));
}

#[test]
fn workspace_walker_walks_a_worktree_it_is_rooted_in() {
    let workspace = tempfile::tempdir().unwrap();
    let wt = workspace.path().join("copies/one");
    worktree_at(&wt, "gitdir: /repo/.git/worktrees/one\n");
    std::fs::create_dir_all(wt.join("src")).unwrap();
    std::fs::write(wt.join("src/lib.rs"), "fn lib() {}\n").unwrap();

    let at_root = walked(&wt, &WalkOptions::default());
    assert!(at_root.contains(&wt.join("marker.rs")));
    assert!(at_root.contains(&wt.join("src/lib.rs")));

    let below = walked(&wt.join("src"), &WalkOptions::default());
    assert!(below.contains(&wt.join("src/lib.rs")));
}

#[test]
fn workspace_walker_walks_submodules_and_plain_nested_repositories() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    worktree_at(&root.join("sub"), "gitdir: ../.git/modules/sub\n");
    std::fs::create_dir_all(root.join("nested/.git")).unwrap();
    std::fs::write(root.join("nested/lib.rs"), "fn lib() {}\n").unwrap();

    let paths = walked(root, &WalkOptions::default());
    assert!(paths.contains(&root.join("sub/marker.rs")));
    assert!(paths.contains(&root.join("nested/lib.rs")));
}

#[test]
fn workspace_walker_enters_a_nested_worktree_when_asked() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    worktree_at(
        &root.join("copies/one"),
        "gitdir: /repo/.git/worktrees/one\n",
    );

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
fn workspace_walker_skips_names_and_worktrees_together() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    std::fs::create_dir_all(root.join("target")).unwrap();
    std::fs::write(root.join("target/out.rs"), "x\n").unwrap();
    std::fs::write(root.join("main.rs"), "fn main() {}\n").unwrap();
    worktree_at(
        &root.join("copies/one"),
        "gitdir: /repo/.git/worktrees/one\n",
    );

    let options = WalkOptions {
        skip_names: vec!["target".into()],
        ..WalkOptions::default()
    };
    let paths = walked(root, &options);
    assert!(paths.contains(&root.join("main.rs")));
    assert!(!paths
        .iter()
        .any(|path| path.starts_with(root.join("target"))));
    assert!(!paths
        .iter()
        .any(|path| path.starts_with(root.join("copies/one"))));

    let paths = walked(
        root,
        &WalkOptions {
            enter_worktrees: true,
            ..options
        },
    );
    assert!(paths.contains(&root.join("copies/one/marker.rs")));
    assert!(!paths
        .iter()
        .any(|path| path.starts_with(root.join("target"))));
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
