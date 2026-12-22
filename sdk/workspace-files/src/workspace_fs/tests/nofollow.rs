//! The no-follow primitives: folders, files and listings, the state folder and its modes.

use super::*;

#[test]
fn ensure_dir_rejects_symlinked_component() {
    let workspace = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    link_folder(outside.path(), &workspace.path().join(".lulu"));

    let error =
        ensure_dir_nofollow(workspace.path(), Path::new(".lulu/sessions/s1"), "test").unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
}

#[test]
fn open_file_rejects_a_linked_folder_above_its_target() {
    let workspace = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("events.jsonl"), "{}\n").unwrap();
    link_folder(outside.path(), &workspace.path().join("s1"));

    let error =
        open_file_nofollow(workspace.path(), Path::new("s1/events.jsonl"), "test").unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
}

/// A link as the last part is opened as itself or not at all: what stands
/// between a link put there after the check and the file it names.
#[test]
fn a_link_opened_without_following_is_no_regular_file() {
    let dir = tempfile::tempdir().unwrap();
    let (target, link) = (dir.path().join("real.txt"), dir.path().join("link.txt"));
    std::fs::write(&target, "secret").unwrap();
    #[cfg(unix)]
    symlink(&target, &link).unwrap();
    // A file link takes a privilege on Windows, which CI's runner has.
    #[cfg(windows)]
    if std::os::windows::fs::symlink_file(&target, &link).is_err() {
        return;
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    set_nofollow(&mut options);

    let opened = options.open(&link).and_then(|file| file.metadata());

    assert!(!opened.is_ok_and(|metadata| metadata.is_file()));
}

// A file link takes a privilege on Windows.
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

#[test]
fn list_dir_rejects_symlinked_subdir_by_omission() {
    let workspace = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(workspace.path().join(".agents/skills/real")).unwrap();
    link_folder(
        outside.path(),
        &workspace.path().join(".agents/skills/link"),
    );

    let dirs = list_dir_nofollow(workspace.path(), Path::new(".agents/skills"), "test").unwrap();
    let names: Vec<String> = dirs
        .iter()
        .filter_map(|path| path.file_name().and_then(|name| name.to_str()))
        .map(String::from)
        .collect();
    assert_eq!(names, ["real"]);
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

// POSIX mode bits.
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

// POSIX mode bits.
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

/// A `OneDrive` file or a deduplicated one is a reparse point and no link: its
/// content is not behind a handle opened as itself.
#[test]
fn only_a_reparse_point_that_is_no_link_is_opened_again() {
    const ARCHIVE: u32 = 0x0020;
    const REPARSE_POINT: u32 = 0x0400;
    assert!(content_is_elsewhere(ARCHIVE | REPARSE_POINT, false));
    assert!(!content_is_elsewhere(REPARSE_POINT, true));
    assert!(!content_is_elsewhere(ARCHIVE, false));
}

#[test]
fn a_file_written_over_holds_the_new_content_alone() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("spill.txt");
    write_file_nofollow(&file, b"a longer first content", "test").unwrap();
    write_file_nofollow(&file, b"short", "test").unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), b"short");
}
