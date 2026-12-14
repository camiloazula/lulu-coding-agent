//! The locked JSONL file: a prune that loses nothing, a held lock, owner-only modes.

use super::*;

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
