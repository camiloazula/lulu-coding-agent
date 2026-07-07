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
    std::fs::create_dir_all(workspace.path().join(".lulu/skills/a")).unwrap();
    std::fs::create_dir_all(workspace.path().join(".lulu/skills/b")).unwrap();
    std::fs::write(workspace.path().join(".lulu/skills/not-dir"), "x").unwrap();

    let dirs = list_dir_nofollow(workspace.path(), Path::new(".lulu/skills"), "test").unwrap();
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
    std::fs::create_dir_all(workspace.path().join(".lulu/skills/real")).unwrap();
    symlink(outside.path(), workspace.path().join(".lulu/skills/link")).unwrap();

    let dirs = list_dir_nofollow(workspace.path(), Path::new(".lulu/skills"), "test").unwrap();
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
